//! The maintenance drone (GAME.md): the player's and every opponent's
//! model, made in code. A squat walker: a flat hull on two piston legs, a
//! sensor turret with one round lens on top, a manipulator arm on the right
//! that holds the weapon and a short tool arm on the left. Skins paint it
//! per character.
//!
//! The engine's player model is three MD3 files joined by tags: `lower`
//! (legs, `tag_torso`), `upper` (hull and arms, `tag_head`, `tag_weapon`)
//! and `head`; `animation.cfg` names their frame ranges. The parts are
//! rigid and the frames are poses of them, computed here.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use q3_content::image::Rgba;
use q3_content::noise;

use crate::md3::{Mesh, Model, Surface, Tag, Vertex};

/// The model's directory under `models/players`.
pub const MODEL: &str = "drone";

/// The skins: the pilot's and the four opponents', with their paint (RGB).
pub const SKINS: [(&str, [f32; 3]); 5] = [
    ("default", [0.32, 0.45, 0.58]), // the pilot: steel blue
    ("tallow", [0.78, 0.70, 0.46]),  // pale wax
    ("gauge", [0.42, 0.50, 0.38]),   // instrument green
    ("rook", [0.16, 0.16, 0.18]),    // soot black (red lens)
    ("cinder", [0.70, 0.32, 0.12]),  // burnt orange
];

/// The lens colour of a skin.
pub fn lens_colour(skin: &str) -> [f32; 3] {
    match skin {
        "rook" => [1.0, 0.15, 0.1],
        "cinder" => [1.0, 0.75, 0.2],
        "tallow" => [0.9, 1.0, 0.6],
        "gauge" => [0.4, 1.0, 0.55],
        _ => [0.35, 0.85, 1.0],
    }
}

// ---- affine transforms ------------------------------------------------

/// A rigid transform: rotation matrix (rows) and translation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Xf {
    pub m: [[f32; 3]; 3],
    pub t: [f32; 3],
}

impl Xf {
    pub const ID: Xf = Xf {
        m: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        t: [0.0; 3],
    };

    fn apply_dir(&self, v: [f32; 3]) -> [f32; 3] {
        let m = &self.m;
        [
            m[0][0] * v[0] + m[0][1] * v[1] + m[0][2] * v[2],
            m[1][0] * v[0] + m[1][1] * v[1] + m[1][2] * v[2],
            m[2][0] * v[0] + m[2][1] * v[1] + m[2][2] * v[2],
        ]
    }

    pub fn apply(&self, p: [f32; 3]) -> [f32; 3] {
        let r = self.apply_dir(p);
        [r[0] + self.t[0], r[1] + self.t[1], r[2] + self.t[2]]
    }

    /// `self` after `other` (`other` applied first).
    pub fn then(&self, other: &Xf) -> Xf {
        let mut m = [[0.0; 3]; 3];
        for (i, row) in m.iter_mut().enumerate() {
            for (j, v) in row.iter_mut().enumerate() {
                *v = (0..3).map(|k| other.m[i][k] * self.m[k][j]).sum();
            }
        }
        Xf {
            m,
            t: other.apply(self.t),
        }
    }

    /// A rotation by `angle` about the axis `axis` (0 x roll, 1 y pitch,
    /// 2 z yaw) through `pivot`. Positive pitch tips +x downwards.
    pub fn rot(axis: usize, angle: f32, pivot: [f32; 3]) -> Xf {
        let (s, c) = angle.sin_cos();
        let m = match axis {
            0 => [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]],
            1 => [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]],
            _ => [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]],
        };
        let r = Xf { m, t: [0.0; 3] };
        let rp = r.apply(pivot);
        Xf {
            m,
            t: [pivot[0] - rp[0], pivot[1] - rp[1], pivot[2] - rp[2]],
        }
    }

    pub fn shift(t: [f32; 3]) -> Xf {
        Xf { t, ..Xf::ID }
    }

    /// The tag of this transform applied to the frame `origin` with the
    /// model's own axes.
    pub fn tag(&self, origin: [f32; 3]) -> Tag {
        let o = self.apply(origin);
        let axis = [
            self.apply_dir([1.0, 0.0, 0.0]),
            self.apply_dir([0.0, 1.0, 0.0]),
            self.apply_dir([0.0, 0.0, 1.0]),
        ];
        Tag { origin: o, axis }
    }
}

fn transformed(mesh: &Mesh, xf: &Xf) -> Vec<Vertex> {
    mesh.verts
        .iter()
        .map(|v| Vertex {
            pos: xf.apply(v.pos),
            normal: xf.apply_dir(v.normal),
        })
        .collect()
}

// ---- animations -------------------------------------------------------

/// One animation of `animation.cfg`: its frames and rate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Anim {
    pub name: &'static str,
    pub frames: usize,
    pub looping: bool,
    pub fps: u32,
}

const fn anim(name: &'static str, frames: usize, looping: bool, fps: u32) -> Anim {
    Anim {
        name,
        frames,
        looping,
        fps,
    }
}

/// The death animations, in both `lower` and `upper` (BOTH_*), each
/// followed by its one-frame dead pose.
pub const DEATHS: [Anim; 3] = [
    anim("death1", 8, false, 18),
    anim("death2", 8, false, 18),
    anim("death3", 8, false, 18),
];

/// The torso animations (TORSO_*), in `upper` after the deaths.
pub const TORSO: [Anim; 7] = [
    anim("gesture", 12, false, 12),
    anim("attack", 4, false, 15),
    anim("attack2", 6, false, 15),
    anim("drop", 4, false, 15),
    anim("raise", 4, false, 15),
    anim("stand", 4, true, 5),
    anim("stand2", 4, true, 5),
];

/// The leg animations (LEGS_*), in `lower` after the deaths.
pub const LEGS: [Anim; 12] = [
    anim("walkcr", 8, true, 12),
    anim("walk", 8, true, 12),
    anim("run", 8, true, 16),
    anim("back", 8, true, 14),
    anim("swim", 8, true, 10),
    anim("jump", 4, false, 12),
    anim("land", 4, false, 12),
    anim("jumpb", 4, false, 12),
    anim("landb", 4, false, 12),
    anim("idle", 4, true, 5),
    anim("idlecr", 4, true, 5),
    anim("turn", 4, true, 12),
];

/// The frames of a death: 8 falling, then the dead pose (the last one).
const DEATH_FRAMES: usize = 8;

/// `animation.cfg`. Leg frames are numbered after the torso's, as the
/// engine's convention is (it subtracts the torso's count when loading).
pub fn animation_cfg() -> String {
    let mut out = String::from(
        "// Ferrovane maintenance drone (fv-content drone.rs)\nsex n\nfootsteps mech\n\n",
    );
    let mut frame = 0;
    for d in DEATHS {
        out.push_str(&format!(
            "{frame}\t{}\t0\t{}\t// {}\n",
            d.frames, d.fps, d.name
        ));
        out.push_str(&format!(
            "{}\t1\t0\t{}\t// dead\n",
            frame + d.frames - 1,
            d.fps
        ));
        frame += d.frames;
    }
    for t in TORSO {
        let loops = if t.looping { t.frames } else { 0 };
        out.push_str(&format!(
            "{frame}\t{}\t{loops}\t{}\t// {}\n",
            t.frames, t.fps, t.name
        ));
        frame += t.frames;
    }
    for l in LEGS {
        let loops = if l.looping { l.frames } else { 0 };
        out.push_str(&format!(
            "{frame}\t{}\t{loops}\t{}\t// {}\n",
            l.frames, l.fps, l.name
        ));
        frame += l.frames;
    }
    out
}

/// A pose of the legs: the hull's height and pitch, each leg's hip and
/// knee angles, and the whole body's fall (for deaths).
#[derive(Debug, Clone, Copy, Default)]
struct LegPose {
    bob: f32,
    hips: [f32; 2],
    knees: [f32; 2],
    crouch: f32,
    fall: Xf2,
}

/// The whole body falling: rotation `angle` about `axis` through the point
/// on the ground under the drone, and a drop.
#[derive(Debug, Clone, Copy, Default)]
struct Xf2 {
    axis: usize,
    angle: f32,
    drop: f32,
}

impl Xf2 {
    fn xf(&self) -> Xf {
        let pivot = match self.axis {
            1 => [if self.angle < 0.0 { -14.0 } else { 14.0 }, 0.0, -24.0],
            _ => [0.0, if self.angle < 0.0 { 14.0 } else { -14.0 }, -24.0],
        };
        Xf::rot(self.axis, self.angle, pivot).then(&Xf::shift([0.0, 0.0, -self.drop]))
    }
}

fn ease(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

/// The legs' pose `f` of `frames` in leg animation `name` (or a death).
fn leg_pose(name: &str, f: usize, frames: usize) -> LegPose {
    let t = f as f32 / frames as f32;
    let phase = t * TAU;
    let mut p = LegPose::default();
    match name {
        "walk" | "walkcr" | "run" | "back" | "swim" => {
            let (swing, lift) = match name {
                "run" => (0.75, 0.9),
                "swim" => (0.3, 0.2),
                _ => (0.45, 0.6),
            };
            let dir = if name == "back" { -1.0 } else { 1.0 };
            p.hips = [dir * swing * phase.sin(), -dir * swing * phase.sin()];
            p.knees = [
                lift * (0.5 - 0.5 * phase.cos()).max(0.0),
                lift * (0.5 + 0.5 * phase.cos()),
            ];
            p.bob = if name == "run" {
                1.5 * (2.0 * phase).cos().abs()
            } else {
                0.8 * (2.0 * phase).cos().abs()
            };
            if name == "walkcr" {
                p.crouch = 8.0;
            }
        }
        "jump" | "jumpb" => {
            let k = ease(t + 0.25);
            p.hips = [-0.5 * k, -0.3 * k];
            p.knees = [1.0 * k, 0.8 * k];
        }
        "land" | "landb" => {
            let k = 1.0 - ease(t + 0.25);
            p.knees = [0.9 * k, 0.9 * k];
            p.crouch = 6.0 * k;
        }
        "idle" | "idlecr" => {
            p.bob = 0.4 * phase.sin();
            if name == "idlecr" {
                p.crouch = 8.0;
            }
        }
        "turn" => {
            p.hips = [0.25 * phase.sin(), -0.25 * phase.sin()];
        }
        "death1" | "death2" | "death3" => {
            let k = ease(((f as f32) / (DEATH_FRAMES - 1) as f32).min(1.0));
            let (axis, angle) = match name {
                "death1" => (1, -FRAC_PI_2 * 0.95),
                "death2" => (1, FRAC_PI_2 * 0.95),
                _ => (0, FRAC_PI_2 * 0.95),
            };
            p.fall = Xf2 {
                axis,
                angle: angle * k,
                drop: 4.0 * k,
            };
            p.knees = [1.2 * k, 0.6 * k];
        }
        _ => {}
    }
    if p.crouch > 0.0 && p.knees == [0.0, 0.0] {
        p.knees = [0.9, 0.9];
    }
    p
}

/// A pose of the hull and arms: the weapon arm's pitch and reach, the tool
/// arm's swing, the hull's lean.
#[derive(Debug, Clone, Copy, Default)]
struct UpperPose {
    lean: f32,
    arm_pitch: f32,
    arm_push: f32,
    tool: f32,
    turret: f32,
}

fn upper_pose(name: &str, f: usize, frames: usize) -> UpperPose {
    let t = f as f32 / frames as f32;
    let phase = t * TAU;
    let mut p = UpperPose::default();
    match name {
        "gesture" => {
            p.tool = -1.2 * (phase * 2.0).sin().abs();
            p.turret = 0.5 * phase.sin();
        }
        "attack" => p.arm_push = -4.0 * (1.0 - t),
        "attack2" => {
            p.arm_push = 10.0 * (PI * t).sin();
            p.lean = 0.15 * (PI * t).sin();
        }
        "drop" => p.arm_pitch = 1.0 * ease(t + 0.25),
        "raise" => p.arm_pitch = 1.0 * (1.0 - ease(t + 0.25)),
        "stand" | "stand2" => {
            p.turret = 0.08 * phase.sin();
            p.tool = 0.1 * phase.sin();
        }
        "death1" | "death2" | "death3" => {
            let k = ease(((f as f32) / (DEATH_FRAMES - 1) as f32).min(1.0));
            p.arm_pitch = 1.3 * k;
            p.tool = -k;
            p.turret = 0.6 * k;
        }
        _ => {}
    }
    p
}

// ---- parts ------------------------------------------------------------

/// The hip pivots of the left and right leg.
const HIPS: [[f32; 3]; 2] = [[0.0, 7.0, -6.0], [0.0, -7.0, -6.0]];
/// How far below the hip the knee is.
const THIGH: f32 = 9.0;

struct LegParts {
    pelvis: Mesh,
    thighs: [Mesh; 2],
    shins: [Mesh; 2],
}

fn leg_parts() -> LegParts {
    let mut pelvis = Mesh::default();
    pelvis.cuboid([-8.0, -9.0, -7.0], [8.0, 9.0, 1.0], 32.0);
    pelvis.cylinder(1, -11.0, 11.0, [-5.0, 0.0], 2.5, 8); // hip axle
    let leg = |side: usize| {
        let y = HIPS[side][1];
        let mut thigh = Mesh::default();
        thigh.cuboid([-3.0, y - 2.5, -6.0 - THIGH], [3.0, y + 2.5, -4.0], 32.0);
        let mut shin = Mesh::default();
        // a piston: sleeve and rod, then the foot
        shin.cylinder(2, -21.0, -6.0 - THIGH, [0.0, y], 2.2, 8);
        shin.cylinder(2, -19.0, -6.0 - THIGH + 2.0, [0.0, y], 3.0, 8);
        shin.cuboid([-5.0, y - 4.0, -24.0], [8.0, y + 4.0, -21.0], 32.0);
        (thigh, shin)
    };
    let (t0, s0) = leg(0);
    let (t1, s1) = leg(1);
    LegParts {
        pelvis,
        thighs: [t0, t1],
        shins: [s0, s1],
    }
}

struct UpperParts {
    hull: Mesh,
    arm: Mesh,
    tool: Mesh,
}

/// Where the weapon arm's shoulder is, and where its hand (the weapon's
/// grip) sits relative to the shoulder at rest.
const SHOULDER: [f32; 3] = [2.0, -12.0, 11.0];
const HAND: [f32; 3] = [13.0, 0.0, -3.0];
const TOOL_SHOULDER: [f32; 3] = [2.0, 12.0, 11.0];

fn upper_parts() -> UpperParts {
    let mut hull = Mesh::default();
    // the flat hull, a sloped front plate and a back radiator
    hull.cuboid([-9.0, -11.0, 0.0], [9.0, 11.0, 15.0], 32.0);
    hull.cuboid([9.0, -8.0, 3.0], [12.0, 8.0, 12.0], 32.0);
    hull.cuboid([-13.0, -7.0, 4.0], [-9.0, 7.0, 14.0], 32.0);
    for k in 0..4 {
        let y = -6.0 + 4.0 * k as f32;
        hull.cuboid([-15.0, y - 0.6, 5.0], [-13.0, y + 0.6, 13.0], 32.0);
    }
    // the turret ring the head turns on
    hull.cylinder(2, 15.0, 17.0, [0.0, 0.0], 6.5, 12);
    let mut arm = Mesh::default();
    let [sx, sy, sz] = SHOULDER;
    arm.cylinder(1, sy - 2.0, sy + 2.0, [sz, sx], 3.5, 10);
    arm.cuboid(
        [sx, sy - 2.0, sz - 3.0],
        [sx + 10.0, sy + 2.0, sz + 1.0],
        32.0,
    );
    arm.cuboid(
        [sx + 9.0, sy - 2.5, sz - 6.0],
        [sx + 14.0, sy + 2.5, sz - 1.0],
        32.0,
    );
    let mut tool = Mesh::default();
    let [tx, ty, tz] = TOOL_SHOULDER;
    tool.cylinder(1, ty - 2.0, ty + 2.0, [tz, tx], 3.0, 10);
    tool.cuboid(
        [tx - 1.0, ty - 1.5, tz - 11.0],
        [tx + 2.0, ty + 1.5, tz],
        32.0,
    );
    tool.cuboid(
        [tx - 2.0, ty - 2.0, tz - 14.0],
        [tx + 4.0, ty + 2.0, tz - 11.0],
        32.0,
    );
    UpperParts { hull, arm, tool }
}

fn merged(parts: &[&Mesh]) -> Mesh {
    let mut m = Mesh::default();
    for p in parts {
        m.append(p);
    }
    m
}

fn frames_of(parts: &[&Mesh], xfs: &[Xf]) -> Vec<Vertex> {
    parts
        .iter()
        .zip(xfs)
        .flat_map(|(p, x)| transformed(p, x))
        .collect()
}

/// Every frame's name in a model: the deaths' (with their dead poses) and
/// then `rest`'s.
fn all_frames(rest: &[Anim]) -> Vec<(&'static str, usize, usize)> {
    let mut out = Vec::new();
    for d in DEATHS.iter().chain(rest) {
        for f in 0..d.frames {
            out.push((d.name, f, d.frames));
        }
    }
    out
}

/// `lower.md3`.
pub fn lower() -> Model {
    let p = leg_parts();
    let parts = [
        &p.pelvis,
        &p.thighs[0],
        &p.shins[0],
        &p.thighs[1],
        &p.shins[1],
    ];
    let mesh = merged(&parts);
    let mut surface = Surface {
        name: "l_legs".into(),
        shader: String::new(),
        triangles: mesh.triangles,
        st: mesh.st,
        frames: vec![],
    };
    let mut tags = Vec::new();
    for (name, f, n) in all_frames(&LEGS) {
        let pose = leg_pose(name, f, n);
        let body = Xf::shift([0.0, 0.0, pose.bob - pose.crouch]).then(&pose.fall.xf());
        let mut xfs = vec![body];
        for (side, &hip) in HIPS.iter().enumerate() {
            let knee = [hip[0], hip[1], hip[2] - THIGH];
            let thigh = Xf::rot(1, pose.hips[side] - pose.crouch * 0.05, hip);
            // the shin turns back at the knee; crouching folds it more
            let shin = Xf::rot(1, -pose.knees[side], knee).then(&thigh);
            // keep the feet on the ground while crouched
            let lift = Xf::shift([0.0, 0.0, pose.crouch]);
            xfs.push(thigh.then(&body));
            xfs.push(shin.then(&lift).then(&body));
        }
        surface.frames.push(frames_of(&parts, &xfs));
        tags.push(vec![body.tag([0.0, 0.0, 1.0])]);
    }
    Model {
        name: "lower".into(),
        frames: surface.frames.len(),
        tag_names: vec!["tag_torso".into()],
        tags,
        surfaces: vec![surface],
    }
}

/// `upper.md3`.
pub fn upper() -> Model {
    let p = upper_parts();
    let parts = [&p.hull, &p.arm, &p.tool];
    let mesh = merged(&parts);
    let mut surface = Surface {
        name: "u_hull".into(),
        shader: String::new(),
        triangles: mesh.triangles,
        st: mesh.st,
        frames: vec![],
    };
    let mut tags = Vec::new();
    for (name, f, n) in all_frames(&TORSO) {
        let pose = upper_pose(name, f, n);
        let hull = Xf::rot(1, pose.lean, [0.0, 0.0, 0.0]);
        let arm = Xf::shift([pose.arm_push, 0.0, 0.0])
            .then(&Xf::rot(1, pose.arm_pitch, SHOULDER))
            .then(&hull);
        let tool = Xf::rot(1, pose.tool, TOOL_SHOULDER).then(&hull);
        surface.frames.push(frames_of(&parts, &[hull, arm, tool]));
        let hand = [
            SHOULDER[0] + HAND[0],
            SHOULDER[1] + HAND[1],
            SHOULDER[2] + HAND[2],
        ];
        let head = Xf::rot(2, pose.turret, [0.0, 0.0, 17.0]).then(&hull);
        tags.push(vec![head.tag([0.0, 0.0, 17.0]), arm.tag(hand)]);
    }
    Model {
        name: "upper".into(),
        frames: surface.frames.len(),
        tag_names: vec!["tag_head".into(), "tag_weapon".into()],
        tags,
        surfaces: vec![surface],
    }
}

/// `head.md3`: the sensor turret and its lens.
pub fn head() -> Model {
    let mut turret = Mesh::default();
    turret.cylinder(2, 0.0, 6.0, [0.0, 0.0], 6.0, 14);
    turret.cuboid([-5.0, -3.0, 6.0], [3.0, 3.0, 8.0], 32.0);
    // an antenna
    turret.cylinder(2, 8.0, 14.0, [-3.0, 2.0], 0.5, 6);
    let mut lens = Mesh::default();
    lens.cylinder(0, 4.0, 7.0, [0.0, 3.5], 2.8, 14);
    let mut glass = Mesh::default();
    glass.sphere([7.0, 0.0, 3.5], 2.2, 6, 10);
    let mut lens_all = lens;
    lens_all.append(&glass);
    crate::md3::static_model(
        "head",
        vec![
            turret.surface("h_turret", ""),
            lens_all.surface("h_lens", ""),
        ],
        &[],
    )
}

// ---- skins and textures -----------------------------------------------

/// The paint of the hull: `paint` with panel lines, hazard stripes on the
/// edges, scuffs and soot.
pub fn body_texture(paint: [f32; 3]) -> Rgba {
    Rgba::from_fn(256, 256, |u, v| {
        let scuff = noise::fbm(u, v, 8, 4, 41);
        let soot = noise::fbm(u, v, 3, 3, 42);
        let (px, py) = ((u * 4.0).fract(), (v * 4.0).fract());
        let line = px.min(1.0 - px).min(py.min(1.0 - py)) * 64.0;
        let line = if line < 1.0 { 0.55 } else { 1.0 };
        let bare = ((scuff - 0.62) * 8.0).clamp(0.0, 1.0);
        let mut c = [0.0; 3];
        for k in 0..3 {
            let painted = paint[k] * (0.85 + 0.3 * scuff);
            let metal = 0.55 + 0.1 * scuff;
            c[k] = (painted * (1.0 - bare) + metal * bare) * line * (1.0 - 0.35 * soot);
        }
        // a hazard stripe band near the top of the sheet
        if (0.92..0.97).contains(&v) {
            let stripe = ((u * 16.0 + v * 16.0).fract() < 0.5) as i32 as f32;
            c = [
                0.9 * stripe + 0.08,
                0.7 * stripe + 0.07,
                0.1 * stripe + 0.06,
            ];
        }
        [c[0], c[1], c[2], 1.0]
    })
}

/// The skin file of `part` for `skin`: surface name, shader.
pub fn skin_file(part: &str, skin: &str) -> String {
    let body = format!("models/players/{MODEL}/body_{skin}.tga");
    match part {
        "lower" => format!("l_legs,{body}\ntag_torso,\n"),
        "upper" => format!("u_hull,{body}\ntag_head,\ntag_weapon,\n"),
        _ => format!("h_turret,{body}\nh_lens,models/players/{MODEL}/lens_{skin}\n"),
    }
}

/// The shader script of the lenses: they glow (full bright, a slow pulse).
pub fn lens_shaders() -> String {
    let mut out = String::from("// Ferrovane: the drones' lenses\n");
    for (skin, _) in SKINS {
        let c = lens_colour(skin);
        out.push_str(&format!(
            "models/players/{MODEL}/lens_{skin}\n{{\n\t{{\n\t\tmap $whiteimage\n\t\trgbGen const ( {:.2} {:.2} {:.2} )\n\t}}\n}}\n\n",
            c[0], c[1], c[2]
        ));
    }
    out
}

/// A skin's icon: the drone's lens in its paint, as on a status board.
pub fn icon(skin: &str) -> Rgba {
    let paint = SKINS
        .iter()
        .find(|(s, _)| *s == skin)
        .map_or([0.5; 3], |(_, p)| *p);
    let lens = lens_colour(skin);
    Rgba::from_fn(64, 64, |u, v| {
        let (x, y) = (u - 0.5, v - 0.55);
        let r = (x * x + y * y).sqrt();
        let hull = (x.abs() < 0.42 && (0.25..0.95).contains(&v)) as i32 as f32;
        if r < 0.14 {
            let g = 1.0 - r / 0.14 * 0.5;
            return [lens[0] * g, lens[1] * g, lens[2] * g, 1.0];
        }
        if r < 0.2 {
            return [0.05, 0.05, 0.06, 1.0];
        }
        let shade = 0.7 + 0.3 * (1.0 - v);
        if hull > 0.0 {
            [paint[0] * shade, paint[1] * shade, paint[2] * shade, 1.0]
        } else {
            [0.04, 0.04, 0.05, 1.0]
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animation_cfg_matches_the_models_frames() {
        let cfg = animation_cfg();
        let rows: Vec<Vec<i32>> = cfg
            .lines()
            .filter(|l| l.chars().next().is_some_and(|c| c.is_ascii_digit()))
            .map(|l| {
                l.split_whitespace()
                    .take(4)
                    .map(|n| n.parse().unwrap())
                    .collect()
            })
            .collect();
        // BOTH_DEATH1 .. LEGS_TURN
        assert_eq!(rows.len(), 25);
        let torso_end = rows[12][0] + rows[12][1];
        assert_eq!(torso_end as usize, upper().frames);
        // legs are numbered after the torso; the engine subtracts the skip
        let skip = rows[13][0] - rows[6][0];
        let legs_end = rows[24][0] + rows[24][1] - skip;
        assert_eq!(legs_end as usize, lower().frames);
    }

    #[test]
    fn models_are_within_the_engine_limits_and_tagged() {
        for m in [lower(), upper(), head()] {
            let b = m.to_md3();
            assert_eq!(&b[0..4], b"IDP3");
            for s in &m.surfaces {
                assert!(s.st.len() < 1000, "{}", m.name);
            }
        }
        assert_eq!(lower().tag_names, ["tag_torso"]);
        assert_eq!(upper().tag_names, ["tag_head", "tag_weapon"]);
    }

    #[test]
    fn standing_feet_touch_the_ground() {
        let m = lower();
        // the first idle frame: after the deaths and the leg anims before idle
        let idle = DEATHS.iter().map(|a| a.frames).sum::<usize>()
            + LEGS[..9].iter().map(|a| a.frames).sum::<usize>();
        let lowest = m.surfaces[0].frames[idle]
            .iter()
            .map(|v| v.pos[2])
            .fold(f32::MAX, f32::min);
        assert!((lowest + 24.0).abs() < 1.0, "{lowest}");
    }

    #[test]
    fn transforms_compose_in_order() {
        let a = Xf::shift([1.0, 0.0, 0.0]);
        let b = Xf::rot(2, FRAC_PI_2, [0.0; 3]);
        // shift then turn: (0,0,0) → (1,0,0) → (0,1,0)
        let p = a.then(&b).apply([0.0; 3]);
        assert!((p[0]).abs() < 1e-5 && (p[1] - 1.0).abs() < 1e-5);
    }
}
