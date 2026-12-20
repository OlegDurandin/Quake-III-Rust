//! Ferrovane's six weapons (GAME.md), modelled in code: foundry tools
//! turned into guns. Painted housings whose bevelled edges are worn to
//! bare steel, blued gunmetal, copper windings, rubber grips, brass tanks,
//! braided cables, and a glow in each weapon's colour. Each has its own
//! paint. The materials are PBR (colour, normal and ORM maps, the
//! renderer's `<name>`, `<name>_n`, `<name>_orm`), made from noise.
//!
//! A weapon has its grip at the origin, the barrel along +x, `tag_flash`
//! at the muzzle. The Rivet Punch, Pulse Carbine and Scatter Coil have a
//! part that turns while firing: a `<name>_barrel.md3` on `tag_barrel`,
//! which the cgame spins about x (`CG_MachinegunSpinAngle`). Each weapon
//! has its own first-person mount, `<name>_hand.md3`, whose `tag_weapon`
//! places it in the view.
//!
//! Original: designed here.

use std::collections::BTreeMap;
use std::f32::consts::{PI, TAU};

use q3_content::image::{Rgba, normal_map};
use q3_content::materials::Material;
use q3_content::noise::{fbm, value};

use crate::kit::glow;
use crate::md3::{Mesh, Model, Tag, Xf, static_model};

/// Units of model per texture repeat.
const TILE: f32 = 8.0;

/// A material's shader: `models/fv/gun/<name>`.
pub fn shader(name: &str) -> String {
    format!("models/fv/gun/{name}")
}

const EDGE: &str = "edge";
const GUNMETAL: &str = "gunmetal";
const GRIP: &str = "grip";
const COPPER: &str = "copper";
const BRASS: &str = "brass";
const HAZARD: &str = "hazard";
const CERAMIC: &str = "ceramic";
const VENT: &str = "vent";
const CABLE: &str = "cable";
const SOOT: &str = "soot";

/// The weapons' paints: name and colour.
pub const PAINTS: [(&str, [f32; 3]); 6] = [
    ("paint_ochre", [0.66, 0.45, 0.12]),
    ("paint_slate", [0.22, 0.31, 0.36]),
    ("paint_olive", [0.30, 0.34, 0.18]),
    ("paint_oxide", [0.46, 0.14, 0.07]),
    ("paint_cream", [0.6, 0.56, 0.45]),
    ("paint_navy", [0.11, 0.14, 0.24]),
];

/// One weapon: its model, the turning part if it has one, where its
/// muzzle is, its flash colour (a glow name) and its first-person mount.
pub struct Weapon {
    pub name: &'static str,
    pub model: Model,
    pub barrel: Option<Model>,
    pub muzzle: [f32; 3],
    pub flash: &'static str,
    pub hand: Model,
}

// ---- building -----------------------------------------------------------

/// A model being built: meshes by shader.
#[derive(Default)]
struct Gun {
    parts: BTreeMap<String, Mesh>,
}

impl Gun {
    fn put(&mut self, shader_name: &str, mut m: Mesh, xf: &Xf) {
        m.transform(xf);
        self.parts.entry(shader_name.to_owned()).or_default().append(&m);
    }

    /// A bevelled block in `paint` (a material name), its edges bare.
    fn block(&mut self, paint: &str, lo: [f32; 3], hi: [f32; 3], bevel: f32) {
        self.block_at(paint, lo, hi, bevel, &Xf::ID);
    }

    fn block_at(&mut self, paint: &str, lo: [f32; 3], hi: [f32; 3], bevel: f32, xf: &Xf) {
        let (mut faces, mut edges) = (Mesh::default(), Mesh::default());
        faces.bevel_box(&mut edges, lo, hi, bevel, TILE);
        self.put(&shader(paint), faces, xf);
        self.put(&shader(EDGE), edges, xf);
    }

    /// A turned part (profile about x) in material `mat`, placed by `xf`.
    fn turned(&mut self, mat: &str, profile: &[[f32; 2]], sides: usize, xf: &Xf) {
        let mut m = Mesh::default();
        m.lathe(profile, sides, TILE);
        self.put(&shader(mat), m, xf);
    }

    /// A glowing turned part.
    fn glowing(&mut self, colour: &str, profile: &[[f32; 2]], sides: usize, xf: &Xf) {
        let mut m = Mesh::default();
        m.lathe(profile, sides, TILE);
        self.put(&glow(colour), m, xf);
    }

    fn glow_block(&mut self, colour: &str, lo: [f32; 3], hi: [f32; 3]) {
        let mut m = Mesh::default();
        m.cuboid(lo, hi, TILE);
        self.put(&glow(colour), m, &Xf::ID);
    }

    /// A cable or pipe through the control points `path`, smoothed.
    fn cable(&mut self, mat: &str, path: &[[f32; 3]], radius: f32) {
        let mut m = Mesh::default();
        m.tube(&smooth(path, 6), radius, 10, TILE);
        self.put(&shader(mat), m, &Xf::ID);
    }

    /// The pistol grip under the housing at `x`, its top at `top`, raked
    /// back, with a trigger and its guard.
    fn grip(&mut self, x: f32, top: f32) {
        let rake = Xf::turn(1, 0.28).then(&Xf::at([x, 0.0, top]));
        self.block_at(GRIP, [-1.7, -1.35, -7.2], [1.5, 1.35, 0.2], 0.55, &rake);
        // the finger grooves: rubber ribs on the front
        for k in 0..3 {
            let z = -1.9 - 1.6 * k as f32;
            self.block_at(GRIP, [1.3, -1.2, z - 0.5], [1.85, 1.2, z + 0.5], 0.25, &rake);
        }
        self.block(GUNMETAL, [x + 1.9, -0.35, top - 2.6], [x + 2.6, 0.35, top + 0.1], 0.15);
        self.cable(EDGE, &[[x + 1.4, 0.0, top - 3.7], [x + 3.4, 0.0, top - 3.5], [x + 4.4, 0.0, top - 1.8], [x + 4.4, 0.0, top]], 0.3);
    }

    fn model(self, name: &str, tags: &[(&str, Tag)]) -> Model {
        let surfaces = self
            .parts
            .iter()
            .flat_map(|(sh, m)| m.split(990, 1900).into_iter().map(move |piece| (sh, piece)))
            .enumerate()
            .map(|(i, (sh, m))| m.surface(&format!("{name}_{i}"), sh))
            .collect();
        static_model(name, surfaces, tags)
    }
}

/// Catmull-Rom through the points, `steps` a segment.
fn smooth(p: &[[f32; 3]], steps: usize) -> Vec<[f32; 3]> {
    let n = p.len();
    let at = |i: isize| p[i.clamp(0, n as isize - 1) as usize];
    let mut out = Vec::new();
    for i in 0..n as isize - 1 {
        let (p0, p1, p2, p3) = (at(i - 1), at(i), at(i + 1), at(i + 2));
        for s in 0..steps {
            let t = s as f32 / steps as f32;
            let (t2, t3) = (t * t, t * t * t);
            out.push([0, 1, 2].map(|k| {
                0.5 * (2.0 * p1[k] + (p2[k] - p0[k]) * t + (2.0 * p0[k] - 5.0 * p1[k] + 4.0 * p2[k] - p3[k]) * t2 + (3.0 * p1[k] - p0[k] - 3.0 * p2[k] + p3[k]) * t3)
            }));
        }
    }
    out.push(p[n - 1]);
    out
}

// ---- profiles (x along the axis, r the radius) ---------------------------

/// A closed rod.
fn rod(x0: f32, x1: f32, r: f32) -> Vec<[f32; 2]> {
    vec![[x0, 0.0], [x0, r], [x1, r], [x1, 0.0]]
}

/// A rod with chamfered ends.
fn bar(x0: f32, x1: f32, r: f32, c: f32) -> Vec<[f32; 2]> {
    vec![[x0, 0.0], [x0, r - c], [x0 + c, r], [x1 - c, r], [x1, r - c], [x1, 0.0]]
}

/// A band standing proud of a surface of radius `r` by `d`.
fn band(x0: f32, x1: f32, r: f32, d: f32) -> Vec<[f32; 2]> {
    vec![[x0, r - 0.05], [x0, r + d], [x1, r + d], [x1, r - 0.05]]
}

/// A capsule: a tank with domed ends (half-ellipses `0.6 r` deep).
fn capsule(x0: f32, x1: f32, r: f32) -> Vec<[f32; 2]> {
    let n = 6;
    let e = 0.6 * r;
    let dome = |i: usize| PI * 0.5 * i as f32 / n as f32;
    let mut out: Vec<[f32; 2]> = (0..=n).map(|i| [x0 + e * (1.0 - dome(i).cos()), r * dome(i).sin()]).collect();
    out.extend((0..=n).rev().map(|i| [x1 - e * (1.0 - dome(i).cos()), r * dome(i).sin()]));
    out
}

/// A wound coil: `turns` ridges of wire over radius `r`, closed ends.
fn coil(x0: f32, x1: f32, r: f32, turns: usize) -> Vec<[f32; 2]> {
    let w = (x1 - x0) / turns as f32;
    let d = (w * 0.45).min(0.35);
    let mut p = vec![[x0, 0.0], [x0, r]];
    for i in 0..turns {
        for k in 1..=4 {
            let t = k as f32 / 4.0;
            p.push([x0 + w * (i as f32 + t), r + d * (PI * t).sin()]);
        }
    }
    p.push([x1, 0.0]);
    p
}

/// A ring of round section (a torus) at `x`: radius `r`, wire `w`.
fn torus(x: f32, r: f32, w: f32) -> Vec<[f32; 2]> {
    (0..=12)
        .map(|i| {
            // clockwise in (x, r) so the normals face out
            let a = -(i as f32) / 12.0 * TAU - PI * 0.5;
            [x + w * a.cos(), r + w * a.sin()]
        })
        .collect()
}

// ---- the weapons --------------------------------------------------------

/// How a weapon kicks when it fires: at the peak it moves `back` (towards
/// the eye; negative thrusts forward), `up`, pitches its muzzle up by
/// `pitch` and rolls by `roll` (radians); `settle` is the share of the
/// peak left at each of the six frames of the shot.
#[derive(Debug, Clone, Copy)]
pub struct Kick {
    pub back: f32,
    pub up: f32,
    pub pitch: f32,
    pub roll: f32,
    pub settle: [f32; 6],
}

/// A quick kick that is gone by the end of the shot.
const SNAP: [f32; 6] = [1.0, 0.7, 0.42, 0.2, 0.07, 0.0];

/// The frames of a first-person mount (`CG_MapTorsoToWeaponFrame`): 0 at
/// rest, 1-6 the shot (TORSO_ATTACK and ATTACK2), 6-14 the drop and the
/// raise of a weapon change (TORSO_DROP and TORSO_RAISE, which follow it).
pub const HAND_FRAMES: usize = 15;

/// A first-person mount whose `tag_weapon` puts the grip at `at` (forward,
/// left, up from the eye), the muzzle turned a little in towards the
/// crosshair so the weapon's left side shows; animated by the frames of
/// [`HAND_FRAMES`]: the weapon's own kick, and the drop and raise.
fn hand(name: &str, at: [f32; 3], kick: Kick) -> Model {
    let pose = |back: f32, down: f32, pitch: f32, roll: f32| {
        // rest: nose up 0.04, turned in 0.17; then the kick's offsets
        let r = Xf::turn(0, roll).then(&Xf::turn(1, -0.04 + pitch)).then(&Xf::turn(2, 0.17));
        Tag { origin: [at[0] - back, at[1], at[2] - down], axis: [r.vector([1.0, 0.0, 0.0]), r.vector([0.0, 1.0, 0.0]), r.vector([0.0, 0.0, 1.0])] }
    };
    let ease = |t: f32| t * t * (3.0 - 2.0 * t);
    let mut frames = vec![pose(0.0, 0.0, 0.0, 0.0)];
    for f in kick.settle {
        frames.push(pose(kick.back * f, -kick.up * f, -kick.pitch * f, kick.roll * f));
    }
    // drop over frames 6-9, raise over 10-13 (the drone's four frames each)
    for k in 1..4 {
        let t = ease(k as f32 / 3.0);
        frames.push(pose(2.0 * t, 9.0 * t, 0.55 * t, -0.25 * t));
    }
    for k in 0..4 {
        let t = ease(1.0 - k as f32 / 3.0);
        frames.push(pose(2.0 * t, 9.0 * t, 0.55 * t, -0.25 * t));
    }
    frames.push(pose(0.0, 0.0, 0.0, 0.0));
    debug_assert_eq!(frames.len(), HAND_FRAMES);
    Model {
        name: format!("{name}_hand"),
        frames: HAND_FRAMES,
        tag_names: vec!["tag_weapon".into()],
        tags: frames.into_iter().map(|t| vec![t]).collect(),
        surfaces: vec![],
    }
}

/// The Coil Lance's charge: its core, eyepiece and capacitor window are
/// dark after a shot and come back over the reload, by the entity colour
/// the cgame ramps up after a rail shot (`rgbGen entity`).
pub const CHARGE: &str = "models/fv/gun/lance_charge";

/// The six weapons.
pub fn weapons() -> Vec<Weapon> {
    vec![rivet_punch(), pulse_carbine(), scatter_coil(), slag_lobber(), arc_welder(), coil_lance()]
}

/// Rivet Punch: a pneumatic rivet driver. An ochre housing, an air tank
/// and its hose on the left, a pressure gauge, and a drum of rivets that
/// turns round the ram while it hammers.
fn rivet_punch() -> Weapon {
    let mut g = Gun::default();
    let axis = Xf::at([0.0, 0.0, 0.6]);
    g.block("paint_ochre", [-7.0, -2.8, -2.0], [7.0, 2.8, 3.2], 0.5);
    g.block(GUNMETAL, [-6.0, -1.3, 3.1], [5.0, 1.3, 3.9], 0.3);
    for k in 0..4 {
        let x = -5.0 + 1.1 * k as f32;
        g.block(GUNMETAL, [x, -1.6, 3.8], [x + 0.5, 1.6, 4.4], 0.12);
    }
    g.turned(GUNMETAL, &[[-9.0, 0.0], [-9.0, 1.5], [-8.5, 2.1], [-7.0, 2.1]], 20, &axis);
    // the nose, a hazard band, the ram and its glowing collar
    g.turned(GUNMETAL, &[[7.0, 0.0], [7.0, 2.6], [8.0, 2.6], [8.5, 2.2], [10.2, 2.0], [10.2, 0.0]], 24, &axis);
    g.turned(HAZARD, &band(8.6, 9.8, 2.12, 0.18), 24, &axis);
    g.turned(EDGE, &[[10.0, 0.0], [10.0, 0.9], [16.0, 0.9], [16.0, 1.25], [17.2, 1.25], [17.6, 1.8], [19.0, 1.8], [19.2, 1.5], [19.2, 0.0]], 20, &axis);
    g.glowing("amber", &band(15.6, 16.0, 1.25, 0.12), 20, &axis);
    // the air tank and its straps, the hose to the nose
    let tank = Xf::at([0.0, 3.7, -0.2]);
    g.turned(BRASS, &capsule(-5.5, 4.0, 1.4), 20, &tank);
    for x in [-3.5, 2.0] {
        g.turned(EDGE, &band(x, x + 0.6, 1.4, 0.12), 20, &tank);
    }
    g.cable(CABLE, &[[4.0, 3.7, -0.2], [5.6, 3.9, 0.4], [6.9, 3.2, 1.9], [7.8, 2.4, 2.6]], 0.42);
    // the gauge on the left, glowing
    let dial = Xf::axis(1).then(&Xf::at([2.5, 2.8, 1.2]));
    g.turned(EDGE, &bar(0.0, 0.5, 1.05, 0.15), 20, &dial);
    g.glowing("amber", &[[0.52, 0.85], [0.52, 0.0]], 20, &dial);
    g.grip(-1.2, -2.0);
    let tag_barrel = [10.2, 0.0, 0.6];
    // the drum: six rivets in a turning cylinder
    let mut b = Gun::default();
    b.turned(GUNMETAL, &[[0.0, 0.0], [0.0, 2.3], [0.4, 2.55], [4.6, 2.55], [5.0, 2.3], [5.0, 0.0]], 24, &Xf::ID);
    for k in 0..6 {
        let a = k as f32 * TAU / 6.0;
        let place = Xf::at([0.0, 2.35 * a.cos(), 2.35 * a.sin()]);
        b.turned(BRASS, &bar(0.5, 4.5, 0.55, 0.15), 10, &place);
        b.turned(EDGE, &[[4.5, 0.0], [4.5, 0.5], [4.9, 0.3], [5.05, 0.0]], 10, &place);
    }
    let muzzle = [19.2, 0.0, 0.6];
    Weapon {
        name: "rivet_punch",
        model: g.model("rivet_punch", &[("tag_flash", Tag::at(muzzle)), ("tag_barrel", Tag::at(tag_barrel))]),
        barrel: Some(b.model("rivet_punch_barrel", &[])),
        muzzle,
        flash: "amber",
        hand: hand("rivet_punch", [7.0, -6.5, -5.0], Kick { back: -3.2, up: 0.0, pitch: -0.02, roll: 0.06, settle: [1.0, 0.55, 0.2, 0.05, 0.0, 0.0] }),
    }
}

/// Pulse Carbine: a slate receiver with a frame stock, a cyan power cell
/// behind the grip, a vented handguard, and an accelerator coil with three
/// glowing strips that spins while it fires.
fn pulse_carbine() -> Weapon {
    let mut g = Gun::default();
    let axis = Xf::at([0.0, 0.0, 0.3]);
    g.block("paint_slate", [-9.0, -2.0, -1.8], [7.0, 2.0, 2.4], 0.45);
    g.block(GUNMETAL, [-7.5, -0.9, 2.3], [9.0, 0.9, 3.0], 0.15);
    for k in 0..11 {
        let x = -7.0 + 1.4 * k as f32;
        g.block(GUNMETAL, [x, -1.05, 2.9], [x + 0.7, 1.05, 3.35], 0.1);
    }
    // the frame stock and its pad
    g.block("paint_slate", [-17.0, -1.4, -3.6], [-9.0, 1.4, -2.3], 0.4);
    g.block("paint_slate", [-17.0, -1.4, -3.6], [-15.4, 1.4, 2.0], 0.4);
    g.block("paint_slate", [-15.6, -1.2, 0.7], [-8.5, 1.2, 2.0], 0.35);
    g.block(GRIP, [-17.9, -1.55, -3.9], [-16.9, 1.55, 2.2], 0.35);
    // the power cell: a frame with a glowing window on each side
    g.block(GUNMETAL, [-6.6, -1.6, -5.6], [-2.6, 1.6, -1.7], 0.3);
    g.glow_block("cyan", [-6.0, -1.72, -5.0], [-3.2, 1.72, -2.5]);
    g.block(EDGE, [-6.8, -1.3, -6.1], [-2.4, 1.3, -5.5], 0.2);
    // handguard, barrel core, muzzle brake with a glowing bore
    g.turned(VENT, &[[7.0, 0.0], [7.0, 2.0], [14.0, 2.0], [14.0, 1.2], [14.6, 1.2], [14.6, 0.0]], 24, &axis);
    g.turned(EDGE, &band(7.2, 7.8, 2.0, 0.15), 24, &axis);
    g.turned(EDGE, &band(13.2, 13.8, 2.0, 0.15), 24, &axis);
    g.turned(GUNMETAL, &rod(14.0, 20.5, 0.55), 12, &axis);
    g.turned(
        GUNMETAL,
        &[
            [20.0, 0.0],
            [20.0, 1.4],
            [20.8, 1.4],
            [20.8, 1.05],
            [21.3, 1.05],
            [21.3, 1.4],
            [22.1, 1.4],
            [22.1, 1.05],
            [22.6, 1.05],
            [22.6, 1.4],
            [23.6, 1.4],
            [24.0, 1.15],
            [24.0, 0.6],
            [23.0, 0.6],
            [23.0, 0.0],
        ],
        20,
        &axis,
    );
    g.glowing("cyan", &[[23.05, 0.6], [23.05, 0.0]], 16, &axis);
    // sights and the charging handle, a cable from the cell forward
    g.block(EDGE, [-6.2, -0.7, 3.3], [-5.2, 0.7, 4.4], 0.15);
    g.block(EDGE, [8.0, -0.25, 3.0], [8.6, 0.25, 4.2], 0.1);
    g.glow_block("cyan", [8.1, -0.15, 4.2], [8.5, 0.15, 4.45]);
    g.block(EDGE, [1.0, 2.0, 0.6], [3.2, 2.7, 1.3], 0.2);
    g.cable(CABLE, &[[-3.0, 1.6, -2.4], [0.0, 2.3, -1.6], [4.0, 2.4, -0.6], [7.2, 1.9, 0.1]], 0.3);
    g.grip(0.2, -1.8);
    let tag_barrel = [14.6, 0.0, 0.3];
    // the accelerator: copper windings and three glowing strips
    let mut b = Gun::default();
    b.turned(COPPER, &coil(0.0, 5.4, 1.15, 9), 20, &Xf::ID);
    b.turned(GUNMETAL, &bar(-0.2, 0.3, 1.7, 0.1), 20, &Xf::ID);
    b.turned(GUNMETAL, &bar(5.1, 5.6, 1.7, 0.1), 20, &Xf::ID);
    for k in 0..3 {
        let turn = Xf::turn(0, k as f32 * TAU / 3.0);
        let mut m = Mesh::default();
        m.cuboid([0.3, -0.22, 1.35], [5.1, 0.22, 1.62], TILE);
        b.put(&glow("cyan"), m, &turn);
    }
    let muzzle = [24.0, 0.0, 0.3];
    Weapon {
        name: "pulse_carbine",
        model: g.model("pulse_carbine", &[("tag_flash", Tag::at(muzzle)), ("tag_barrel", Tag::at(tag_barrel))]),
        barrel: Some(b.model("pulse_carbine_barrel", &[])),
        muzzle,
        flash: "cyan",
        hand: hand("pulse_carbine", [6.0, -6.5, -4.6], Kick { back: 1.1, up: 0.25, pitch: 0.035, roll: 0.02, settle: SNAP }),
    }
}

/// Scatter Coil: a wide olive body with capacitor tanks along its sides
/// and three wound emitters on a turning cluster, a foregrip under it.
fn scatter_coil() -> Weapon {
    let mut g = Gun::default();
    let axis = Xf::at([0.0, 0.0, 0.4]);
    g.block("paint_olive", [-8.0, -3.4, -2.2], [6.0, 3.4, 3.0], 0.6);
    g.block(HAZARD, [-4.0, -2.4, 2.9], [3.0, 2.4, 3.35], 0.15);
    g.block(GUNMETAL, [-10.0, -2.6, -1.6], [-8.0, 2.6, 2.4], 0.4);
    g.block(GRIP, [-13.5, -1.5, -1.5], [-9.8, 1.5, 1.5], 0.45);
    // the capacitors on both sides
    for y in [3.9, -3.9] {
        let cap = Xf::at([0.0, y, 0.0]);
        g.turned(BRASS, &capsule(-6.5, 4.5, 1.25), 20, &cap);
        g.turned(HAZARD, &band(-1.5, -0.2, 1.25, 0.08), 20, &cap);
        for x in [-4.5, 2.4] {
            g.turned(EDGE, &band(x, x + 0.5, 1.25, 0.14), 20, &cap);
        }
    }
    // the front plate the cluster turns in, and the foregrip
    g.turned(GUNMETAL, &bar(6.0, 7.2, 3.3, 0.3), 28, &axis);
    g.turned(GUNMETAL, &rod(7.0, 8.0, 0.8), 12, &axis);
    g.block(GRIP, [2.0, -1.3, -6.2], [4.8, 1.3, -2.0], 0.5);
    g.grip(-3.6, -2.2);
    let tag_barrel = [7.2, 0.0, 0.4];
    // the cluster: three emitters about a spindle, held by a plate
    let mut b = Gun::default();
    b.turned(GUNMETAL, &rod(0.0, 9.0, 0.8), 12, &Xf::ID);
    b.turned(GUNMETAL, &bar(5.6, 6.3, 2.9, 0.2), 24, &Xf::ID);
    for k in 0..3 {
        let a = PI * 0.5 + k as f32 * TAU / 3.0;
        let place = Xf::at([0.0, 1.75 * a.cos(), 1.75 * a.sin()]);
        b.turned(COPPER, &coil(0.0, 7.8, 0.85, 12), 16, &place);
        b.turned(EDGE, &[[7.8, 0.0], [7.8, 1.0], [9.4, 1.25], [10.0, 1.25], [10.0, 0.75], [9.2, 0.7], [9.2, 0.0]], 16, &place);
        b.glowing("cyan", &[[9.25, 0.7], [9.25, 0.0]], 12, &place);
    }
    let muzzle = [17.2, 0.0, 0.4];
    Weapon {
        name: "scatter_coil",
        model: g.model("scatter_coil", &[("tag_flash", Tag::at(muzzle)), ("tag_barrel", Tag::at(tag_barrel))]),
        barrel: Some(b.model("scatter_coil_barrel", &[])),
        muzzle,
        flash: "cyan",
        hand: hand("scatter_coil", [7.0, -7.0, -5.2], Kick { back: 4.6, up: 1.4, pitch: 0.26, roll: 0.07, settle: SNAP }),
    }
}

/// Slag Lobber: a short finned barrel blackened by heat, a crucible of
/// molten slag on top that feeds it through a brass pipe, a valve wheel.
fn slag_lobber() -> Weapon {
    let mut g = Gun::default();
    let axis = Xf::at([0.0, 0.0, 0.8]);
    g.block("paint_oxide", [-9.0, -2.8, -2.4], [2.5, 2.8, 3.0], 0.5);
    g.turned(GUNMETAL, &[[2.0, 0.0], [2.0, 2.8], [4.0, 2.8], [4.0, 2.4], [14.0, 2.4], [14.0, 2.9], [17.0, 2.9], [17.0, 0.0]], 24, &axis);
    for k in 0..5 {
        let x = 8.2 + 1.15 * k as f32;
        g.turned(SOOT, &bar(x, x + 0.4, 3.5, 0.1), 24, &axis);
    }
    g.turned(EDGE, &band(4.4, 7.2, 2.4, 0.3), 24, &axis);
    g.turned(SOOT, &[[16.8, 2.95], [17.4, 2.8], [18.2, 2.8], [18.2, 1.8], [17.4, 1.8], [17.4, 0.0]], 24, &axis);
    g.glowing("molten", &[[17.45, 1.82], [17.45, 0.0]], 20, &axis);
    // the crucible: a bowl on the body, molten inside, a hazard band
    let up = Xf::axis(2).then(&Xf::at([-3.4, 0.0, 3.0]));
    g.turned(SOOT, &[[0.0, 0.0], [0.0, 2.2], [0.3, 2.4], [2.4, 2.8], [2.7, 2.8], [2.7, 2.45], [1.1, 2.1], [1.1, 0.0]], 24, &up);
    g.glowing("molten", &[[1.9, 2.28], [1.9, 0.0]], 24, &up);
    g.turned(HAZARD, &[[0.7, 2.5], [1.5, 2.65]], 24, &up);
    g.cable(GUNMETAL, &[[-1.0, 0.0, 4.2], [0.8, 0.0, 4.3], [2.4, 0.0, 3.9], [3.4, 0.0, 3.4]], 0.42);
    // the valve wheel on the left
    let wheel = Xf::axis(1).then(&Xf::at([-6.4, 2.8, 0.6]));
    g.turned(GUNMETAL, &rod(0.0, 0.6, 0.35), 10, &wheel);
    g.turned(EDGE, &torus(0.6, 1.15, 0.2), 16, &wheel);
    for k in 0..3 {
        let turn = Xf::turn(1, k as f32 * TAU / 3.0).then(&Xf::at([-6.4, 3.4, 0.6]));
        let mut m = Mesh::default();
        m.cuboid([-0.12, -0.12, 0.0], [0.12, 0.12, 1.1], TILE);
        g.put(&shader(EDGE), m, &turn);
    }
    g.block(GRIP, [5.0, -1.3, -6.0], [7.0, 1.3, -1.6], 0.5);
    g.grip(-5.2, -2.4);
    let muzzle = [18.2, 0.0, 0.8];
    Weapon {
        name: "slag_lobber",
        model: g.model("slag_lobber", &[("tag_flash", Tag::at(muzzle))]),
        barrel: None,
        muzzle,
        flash: "molten",
        hand: hand("slag_lobber", [7.0, -7.0, -5.6], Kick { back: 3.8, up: 0.8, pitch: 0.19, roll: -0.06, settle: [1.0, 0.8, 0.55, 0.3, 0.12, 0.0] }),
    }
}

/// Arc Welder: a cream welding unit with a carry handle, a gas bottle on
/// the left, a cage round a glowing coil, a ribbed ceramic insulator and
/// two copper electrodes; its power cable trails away behind.
fn arc_welder() -> Weapon {
    let mut g = Gun::default();
    let axis = Xf::at([0.0, 0.0, 0.6]);
    g.block("paint_cream", [-8.0, -2.4, -1.8], [5.0, 2.4, 3.0], 0.5);
    g.block(GUNMETAL, [-8.6, -2.0, -1.2], [-7.8, 2.0, 2.4], 0.2);
    g.cable(GRIP, &[[-5.0, 0.0, 2.9], [-4.6, 0.0, 4.2], [1.4, 0.0, 4.2], [1.8, 0.0, 2.9]], 0.42);
    // the gas bottle and its valve
    let bottle = Xf::at([0.0, 3.5, -0.6]);
    g.turned(GUNMETAL, &capsule(-6.5, 3.0, 1.3), 20, &bottle);
    g.turned(HAZARD, &band(-2.5, -1.0, 1.3, 0.08), 20, &bottle);
    g.turned(BRASS, &rod(2.9, 4.0, 0.45), 10, &bottle);
    g.cable(BRASS, &[[4.0, 3.5, -0.6], [4.8, 3.2, 0.0], [5.2, 2.2, 0.6]], 0.22);
    // the cage: rings, bars, a violet core
    g.glowing("violet", &rod(5.0, 11.0, 0.95), 16, &axis);
    for x in [5.0, 10.4] {
        g.turned(EDGE, &bar(x, x + 0.6, 2.1, 0.12), 24, &axis);
    }
    for k in 0..6 {
        let a = k as f32 * TAU / 6.0 + 0.3;
        let (y, z) = (1.75 * a.cos(), 0.6 + 1.75 * a.sin());
        g.cable(EDGE, &[[5.3, y, z], [10.7, y, z]], 0.2);
    }
    // the insulator and the electrodes
    let mut ribs = vec![[10.9, 0.0], [10.9, 1.2]];
    for k in 0..5 {
        let x = 11.0 + 0.8 * k as f32;
        ribs.extend([[x + 0.1, 1.75], [x + 0.35, 1.75], [x + 0.5, 1.2], [x + 0.8, 1.2]]);
    }
    ribs.push([15.0, 0.0]);
    g.turned(CERAMIC, &ribs, 24, &axis);
    for y in [-0.9, 0.9] {
        let rod_at = Xf::at([0.0, y, 0.6]);
        g.turned(COPPER, &bar(14.8, 20.8, 0.42, 0.08), 12, &rod_at);
        g.turned(EDGE, &[[20.8, 0.0], [20.8, 0.45], [21.4, 0.22], [21.6, 0.0]], 12, &rod_at);
    }
    g.glowing("violet", &[[21.3, 0.0], [21.3, 0.25], [21.8, 0.12], [21.9, 0.0]], 10, &axis);
    // the power cable, out of the back and down
    g.cable(CABLE, &[[-8.4, 0.0, 0.2], [-10.2, 0.0, -0.4], [-11.2, 0.5, -3.0], [-10.6, 1.0, -6.4], [-9.4, 1.5, -9.0]], 0.7);
    g.grip(-2.4, -1.8);
    let muzzle = [21.9, 0.0, 0.6];
    Weapon {
        name: "arc_welder",
        model: g.model("arc_welder", &[("tag_flash", Tag::at(muzzle))]),
        barrel: None,
        muzzle,
        flash: "violet",
        hand: hand("arc_welder", [7.0, -6.5, -5.0], Kick { back: 0.5, up: 0.15, pitch: 0.01, roll: 0.015, settle: [1.0, -0.6, 0.8, -0.4, 0.3, 0.0] }),
    }
}

/// Coil Lance: a long navy body with a stock and cheek rest, twin steel
/// rails through seven copper coils, an amber core, a scope.
fn coil_lance() -> Weapon {
    let mut g = Gun::default();
    let axis = Xf::at([0.0, 0.0, 0.6]);
    g.block("paint_navy", [-10.0, -2.0, -2.0], [6.0, 2.0, 2.6], 0.45);
    g.block("paint_navy", [-20.0, -1.5, -3.2], [-10.0, 1.5, 1.6], 0.5);
    g.block(GRIP, [-20.9, -1.65, -3.5], [-19.9, 1.65, 1.8], 0.3);
    g.block(GRIP, [-17.0, -1.25, 1.5], [-11.0, 1.25, 2.4], 0.35);
    // the rails, the spine, the coils, the core
    for y in [-1.3, 1.3] {
        g.block(EDGE, [6.0, y - 0.4, -0.5], [34.0, y + 0.4, 1.7], 0.15);
    }
    g.block(GUNMETAL, [6.0, -0.9, -0.9], [30.0, 0.9, -0.3], 0.15);
    for k in 0..7 {
        let x = 8.5 + 3.4 * k as f32;
        g.turned(COPPER, &[[x, 1.15], [x, 2.15], [x + 0.3, 2.4], [x + 1.6, 2.4], [x + 1.9, 2.15], [x + 1.9, 1.15]], 24, &axis);
    }
    let mut core = Mesh::default();
    core.lathe(&rod(6.0, 33.6, 0.6), 12, TILE);
    g.put(CHARGE, core, &axis);
    g.turned(EDGE, &[[33.0, 1.0], [33.0, 2.3], [34.2, 2.3], [34.2, 1.0]], 24, &axis);
    // the scope on two mounts, its eyepiece glowing
    let scope = Xf::at([0.0, 0.0, 4.0]);
    g.turned(GUNMETAL, &[[-6.0, 0.0], [-6.0, 1.1], [-5.0, 1.1], [-4.5, 0.8], [2.0, 0.8], [2.5, 1.05], [4.0, 1.05], [4.0, 0.0]], 20, &scope);
    let mut eyepiece = Mesh::default();
    eyepiece.lathe(&[[-6.05, 0.0], [-6.05, 0.8]], 16, TILE);
    g.put(CHARGE, eyepiece, &scope);
    for x in [-4.0, 1.0] {
        g.block(EDGE, [x, -0.45, 2.5], [x + 1.0, 0.45, 3.4], 0.12);
    }
    // vanes and a capacitor window on the left
    for k in 0..4 {
        let x = -9.4 + 0.8 * k as f32;
        g.block(GUNMETAL, [x, 1.9, -1.4], [x + 0.3, 2.5, 2.0], 0.08);
    }
    let mut window = Mesh::default();
    window.cuboid([-5.0, 1.95, 0.2], [3.0, 2.1, 1.3], TILE);
    g.put(CHARGE, window, &Xf::ID);
    g.grip(-2.2, -2.0);
    let muzzle = [34.2, 0.0, 0.6];
    Weapon {
        name: "coil_lance",
        model: g.model("coil_lance", &[("tag_flash", Tag::at(muzzle))]),
        barrel: None,
        muzzle,
        flash: "amber",
        hand: hand("coil_lance", [5.0, -6.0, -4.6], Kick { back: 5.5, up: 1.2, pitch: 0.2, roll: 0.04, settle: [1.0, 0.86, 0.64, 0.4, 0.17, 0.0] }),
    }
}

// ---- materials ----------------------------------------------------------

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

fn rgb(c: [f32; 3], k: f32) -> [f32; 4] {
    [c[0] * k, c[1] * k, c[2] * k, 1.0]
}

/// An ORM texel.
fn orm(occlusion: f32, roughness: f32, metallic: f32) -> [f32; 4] {
    [occlusion, roughness, metallic, 1.0]
}

/// Fine lines along u (brushing), 0..1.
fn brushed(u: f32, v: f32, seed: u32) -> f32 {
    value(u, (v * 64.0).fract(), 6, seed) * 0.6 + value(u, (v * 23.0).fract(), 3, seed + 1) * 0.4
}

/// Sparse scratches in both directions, 0..1.
fn scratches(u: f32, v: f32, seed: u32) -> f32 {
    let a = ((value(u, (v * 40.0).fract(), 3, seed) - 0.9) * 14.0).clamp(0.0, 1.0);
    let b = ((value((u * 37.0).fract(), v, 2, seed + 7) - 0.91) * 14.0).clamp(0.0, 1.0);
    a.max(b)
}

/// Where paint has chipped off, 0..1.
fn chips(u: f32, v: f32, seed: u32) -> f32 {
    ((fbm(u, v, 12, 4, seed) - 0.71) * 14.0).clamp(0.0, 1.0)
}

const STEEL: [f32; 3] = [0.44, 0.45, 0.47];

/// A painted housing: orange-peel paint over steel, chipped and scratched
/// to the metal, dirtier in places.
fn paint(name: &'static str, colour: [f32; 3], seed: u32, size: usize) -> Material {
    let wear = move |u: f32, v: f32| chips(u, v, seed).max(scratches(u, v, seed + 3) * 0.8);
    let grime = move |u: f32, v: f32| fbm(u, v, 3, 3, seed + 5);
    Material {
        name,
        albedo: Rgba::from_fn(size, size, |u, v| {
            let k = 0.82 + 0.18 * grime(u, v) + 0.05 * (fbm(u, v, 32, 2, seed + 9) - 0.5);
            rgb(mix(colour, STEEL, wear(u, v)), k)
        }),
        normal: normal_map(size, size, 3.0, |u, v| fbm(u, v, 48, 2, seed + 9) * 0.04 - chips(u, v, seed) * 0.5),
        orm: Rgba::from_fn(size, size, |u, v| {
            let w = wear(u, v);
            orm(1.0 - 0.3 * chips(u, v, seed), 0.48 + 0.12 * grime(u, v) - 0.2 * w, if w > 0.5 { 1.0 } else { 0.0 })
        }),
    }
}

/// The game's materials besides the paints.
fn metals(size: usize) -> Vec<Material> {
    let knurl = |u: f32, v: f32| {
        let tri = |x: f32| ((x.fract() - 0.5).abs()) * 2.0;
        1.0 - tri((u + v) * 24.0).max(tri((u - v + 1.0) * 24.0))
    };
    let winding = |v: f32| ((v * 40.0 * PI).sin().abs()).powf(0.6);
    let braid = |u: f32, v: f32| {
        let a = (TAU * (u * 8.0 + v * 24.0)).sin();
        let b = (TAU * (u * 8.0 - v * 24.0)).sin();
        (a * b * 0.5 + 0.5).powf(0.7)
    };
    let hole = |u: f32, v: f32| {
        let (x, y) = ((u * 10.0).fract() - 0.5, (v * 10.0).fract() - 0.5);
        let d = (x * x + y * y).sqrt();
        ((0.32 - d) * 30.0).clamp(0.0, 1.0)
    };
    vec![
        Material {
            name: GUNMETAL,
            albedo: Rgba::from_fn(size, size, |u, v| {
                let k = 0.85 + 0.15 * brushed(u, v, 11) + 0.4 * scratches(u, v, 12);
                rgb([0.17, 0.18, 0.2], k)
            }),
            normal: normal_map(size, size, 1.5, |u, v| brushed(u, v, 11) * 0.02 - scratches(u, v, 12) * 0.03),
            orm: Rgba::from_fn(size, size, |u, v| orm(1.0, 0.3 + 0.12 * fbm(u, v, 4, 3, 13) - 0.08 * scratches(u, v, 12), 1.0)),
        },
        Material {
            name: EDGE,
            albedo: Rgba::from_fn(size, size, |u, v| rgb([0.66, 0.67, 0.69], 0.88 + 0.12 * brushed(u, v, 21))),
            normal: normal_map(size, size, 1.5, |u, v| brushed(u, v, 21) * 0.02 - scratches(u, v, 22) * 0.03),
            orm: Rgba::from_fn(size, size, |u, v| orm(1.0, 0.2 + 0.1 * fbm(u, v, 4, 3, 23), 1.0)),
        },
        Material {
            name: GRIP,
            albedo: Rgba::from_fn(size, size, |u, v| rgb([0.055, 0.055, 0.06], 0.9 + 0.5 * knurl(u, v).powi(4))),
            normal: normal_map(size, size, 6.0, |u, v| knurl(u, v) * 0.15),
            orm: Rgba::from_fn(size, size, |u, v| orm(0.75 + 0.25 * knurl(u, v), 0.78 - 0.15 * knurl(u, v).powi(4), 0.0)),
        },
        Material {
            name: COPPER,
            albedo: Rgba::from_fn(size, size, |u, v| {
                let w = winding(v);
                let patina = ((fbm(u, v, 4, 3, 31) - 0.6) * 4.0).clamp(0.0, 1.0) * (1.0 - w);
                rgb(mix([0.86, 0.5, 0.32], [0.32, 0.52, 0.42], patina), 0.55 + 0.45 * w)
            }),
            normal: normal_map(size, size, 4.0, |_, v| winding(v) * 0.12),
            orm: Rgba::from_fn(size, size, |u, v| {
                let w = winding(v);
                let patina = ((fbm(u, v, 4, 3, 31) - 0.6) * 4.0).clamp(0.0, 1.0) * (1.0 - w);
                orm(0.6 + 0.4 * w, 0.28 + 0.4 * patina, if patina > 0.5 { 0.0 } else { 1.0 })
            }),
        },
        Material {
            name: BRASS,
            albedo: Rgba::from_fn(size, size, |u, v| rgb([0.8, 0.62, 0.32], 0.8 + 0.2 * fbm(u, v, 5, 3, 41) + 0.3 * scratches(u, v, 42))),
            normal: normal_map(size, size, 1.5, |u, v| fbm(u, v, 24, 2, 43) * 0.02 - scratches(u, v, 42) * 0.03),
            orm: Rgba::from_fn(size, size, |u, v| orm(1.0, 0.26 + 0.16 * fbm(u, v, 5, 3, 41), 1.0)),
        },
        Material {
            name: HAZARD,
            albedo: Rgba::from_fn(size, size, |u, v| {
                let stripe = if ((u + v) * 4.0).fract() < 0.5 { [0.86, 0.62, 0.08] } else { [0.06, 0.06, 0.06] };
                rgb(mix(stripe, STEEL, chips(u, v, 51)), 0.85 + 0.15 * fbm(u, v, 3, 3, 52))
            }),
            normal: normal_map(size, size, 3.0, |u, v| -chips(u, v, 51) * 0.5),
            orm: Rgba::from_fn(size, size, |u, v| {
                let c = chips(u, v, 51);
                orm(1.0, 0.55 - 0.25 * c, if c > 0.5 { 1.0 } else { 0.0 })
            }),
        },
        Material {
            name: CERAMIC,
            albedo: Rgba::from_fn(size, size, |u, v| rgb([0.84, 0.81, 0.74], 0.9 + 0.1 * fbm(u, v, 6, 3, 61))),
            normal: normal_map(size, size, 1.0, |u, v| fbm(u, v, 16, 2, 62) * 0.01),
            orm: Rgba::from_fn(size, size, |_, _| orm(1.0, 0.16, 0.0)),
        },
        Material {
            name: VENT,
            albedo: Rgba::from_fn(size, size, |u, v| rgb([0.17, 0.18, 0.2], (0.85 + 0.15 * brushed(u, v, 71)) * (1.0 - 0.9 * hole(u, v)))),
            normal: normal_map(size, size, 5.0, |u, v| -hole(u, v) * 0.15),
            orm: Rgba::from_fn(size, size, |u, v| orm(1.0 - 0.8 * hole(u, v), 0.35, 1.0)),
        },
        Material {
            name: CABLE,
            albedo: Rgba::from_fn(size, size, |u, v| rgb([0.1, 0.1, 0.12], 0.6 + 0.6 * braid(u, v))),
            normal: normal_map(size, size, 5.0, |u, v| braid(u, v) * 0.12),
            orm: Rgba::from_fn(size, size, |u, v| orm(0.7 + 0.3 * braid(u, v), 0.6, 0.0)),
        },
        Material {
            name: SOOT,
            albedo: Rgba::from_fn(size, size, |u, v| {
                let heat = fbm(u, v, 3, 3, 81);
                rgb(mix([0.09, 0.08, 0.08], [0.22, 0.17, 0.2], heat), 0.8 + 0.2 * fbm(u, v, 24, 2, 82))
            }),
            normal: normal_map(size, size, 2.0, |u, v| fbm(u, v, 24, 3, 82) * 0.05),
            orm: Rgba::from_fn(size, size, |u, v| orm(1.0, 0.6 + 0.2 * fbm(u, v, 6, 3, 83), 0.7)),
        },
    ]
}

/// Every material of the weapons.
pub fn materials(size: usize) -> Vec<Material> {
    let mut out = metals(size);
    for (i, (name, colour)) in PAINTS.iter().enumerate() {
        out.push(paint(name, *colour, 100 + 10 * i as u32, size));
    }
    out
}

/// The Coil Lance's charge colour, which `rgbGen entity` scales.
pub fn charge_image() -> Rgba {
    Rgba::from_fn(8, 8, |_, _| [1.0, 0.62, 0.18, 1.0])
}

/// The materials' shaders.
pub fn shader_script() -> String {
    let mut out = String::from("// Ferrovane: the weapons' materials (colour, _n, _orm)\n\n");
    for m in materials(1) {
        let s = shader(m.name);
        out.push_str(&format!("{s}\n{{\n\t{{\n\t\tmap {s}.tga\n\t\trgbGen lightingDiffuse\n\t}}\n}}\n\n"));
    }
    out.push_str(&format!("{CHARGE}\n{{\n\t{{\n\t\tmap {CHARGE}.tga\n\t\trgbGen entity\n\t}}\n}}\n\n"));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every weapon has a muzzle, the three that turn a barrel tag and a
    /// barrel; every surface's shader is a material or a glow; the models
    /// write and keep to a size a drone can carry.
    #[test]
    fn the_weapons_are_whole() {
        let names: Vec<String> = materials(4).iter().map(|m| shader(m.name)).collect();
        let w = weapons();
        assert_eq!(w.iter().map(|w| w.name).collect::<Vec<_>>(), ["rivet_punch", "pulse_carbine", "scatter_coil", "slag_lobber", "arc_welder", "coil_lance"]);
        for weapon in &w {
            let turns = weapon.barrel.is_some();
            let tags: Vec<&str> = weapon.model.tag_names.iter().map(String::as_str).collect();
            assert_eq!(tags, if turns { vec!["tag_flash", "tag_barrel"] } else { vec!["tag_flash"] }, "{}", weapon.name);
            assert_eq!(weapon.hand.tag_names, ["tag_weapon"]);
            // the mount rests at frames 0, 6 (the shot's end, the drop's
            // start) and 14, and is lowest mid-change
            let h = &weapon.hand;
            assert_eq!((h.frames, h.tags.len()), (HAND_FRAMES, HAND_FRAMES));
            for f in [6, 14] {
                assert!(h.tags[f][0].origin.iter().zip(h.tags[0][0].origin).all(|(a, b)| (a - b).abs() < 1e-4), "{} frame {f}", weapon.name);
            }
            assert!(h.tags[9][0].origin[2] < h.tags[0][0].origin[2] - 8.0 && h.tags[10][0].origin[2] < h.tags[0][0].origin[2] - 8.0);
            assert_ne!(h.tags[1][0], h.tags[0][0], "{}: no kick", weapon.name);
            assert_eq!(&h.to_md3()[0..4], b"IDP3");
            let all = weapon.model.surfaces.iter().chain(weapon.barrel.iter().flat_map(|b| b.surfaces.iter()));
            for s in all {
                assert!(names.contains(&s.shader) || s.shader.starts_with("models/fv/glow_") || s.shader == CHARGE, "{}: {}", weapon.name, s.shader);
                for v in &s.frames[0] {
                    assert!(v.pos.iter().all(|c| c.abs() < 40.0), "{}: {:?}", weapon.name, v.pos);
                    let l = v.normal.iter().map(|c| c * c).sum::<f32>();
                    assert!((l - 1.0).abs() < 1e-3, "{}: normal {:?}", weapon.name, v.normal);
                }
                assert!(s.triangles.iter().all(|t| t.iter().all(|&i| (i as usize) < s.frames[0].len())));
            }
            assert_eq!(&weapon.model.to_md3()[0..4], b"IDP3");
            let tris: usize = weapon.model.surfaces.iter().map(|s| s.triangles.len()).sum();
            assert!(tris > 800 && tris < 12000, "{}: {tris} triangles", weapon.name);
        }
    }

    /// The faces of a bevelled box and of a turned part point outwards.
    #[test]
    fn faces_point_outwards() {
        let check = |m: &Mesh, centre: [f32; 3]| {
            for t in &m.triangles {
                let [a, b, c] = t.map(|i| m.verts[i as usize].pos);
                let e1 = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
                let e2 = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
                let n = [e1[1] * e2[2] - e1[2] * e2[1], e1[2] * e2[0] - e1[0] * e2[2], e1[0] * e2[1] - e1[1] * e2[0]];
                let area = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
                if area < 1e-6 {
                    continue;
                }
                let mid = [(a[0] + b[0] + c[0]) / 3.0 - centre[0], (a[1] + b[1] + c[1]) / 3.0 - centre[1], (a[2] + b[2] + c[2]) / 3.0 - centre[2]];
                assert!(n[0] * mid[0] + n[1] * mid[1] + n[2] * mid[2] > 0.0, "{t:?}");
            }
        };
        let (mut faces, mut edges) = (Mesh::default(), Mesh::default());
        faces.bevel_box(&mut edges, [-1.0, -2.0, -3.0], [3.0, 2.0, 1.0], 0.4, 8.0);
        check(&faces, [1.0, 0.0, -1.0]);
        check(&edges, [1.0, 0.0, -1.0]);
        assert_eq!((faces.triangles.len(), edges.triangles.len()), (12, 24 + 8));
        let mut m = Mesh::default();
        m.lathe(&bar(-2.0, 2.0, 1.0, 0.2), 12, 8.0);
        check(&m, [0.0; 3]);
        let mut t = Mesh::default();
        t.lathe(&torus(0.0, 2.0, 0.3), 12, 8.0);
        for tri in &t.triangles {
            // a torus: outwards from its tube's centre line
            let p = tri.map(|i| t.verts[i as usize].pos);
            let mid = [0, 1, 2].map(|k| (p[0][k] + p[1][k] + p[2][k]) / 3.0);
            let r = (mid[1] * mid[1] + mid[2] * mid[2]).sqrt();
            let core = [0.0, mid[1] / r * 2.0, mid[2] / r * 2.0];
            check(&Mesh { verts: p.iter().map(|&pos| crate::md3::Vertex { pos, normal: [0.0; 3] }).collect(), st: vec![[0.0; 2]; 3], triangles: vec![[0, 1, 2]] }, core);
        }
        let mut c = Mesh::default();
        c.lathe(&capsule(-3.0, 3.0, 1.0), 12, 8.0);
        check(&c, [0.0; 3]);
        let mut tube = Mesh::default();
        tube.tube(&[[0.0, 0.0, 0.0], [5.0, 0.0, 0.0]], 0.5, 8, 8.0);
        check(&tube, [2.5, 0.0, 0.0]);
    }

    #[test]
    fn every_material_has_its_maps() {
        let m = materials(8);
        assert_eq!(m.len(), 10 + PAINTS.len());
        for mat in &m {
            for img in [&mat.albedo, &mat.normal, &mat.orm] {
                assert_eq!((img.width, img.height), (8, 8), "{}", mat.name);
            }
        }
        let script = shader_script();
        assert!(script.contains("models/fv/gun/paint_ochre\n{") && script.contains("map models/fv/gun/copper.tga"));
    }
}
