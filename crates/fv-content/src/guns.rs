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
use crate::sdf::{Kind, Sculpt};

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
const CABLE: &str = "cable";
const SOOT: &str = "soot";
const PHOSPHATE: &str = "phosphate";
const POLYMER: &str = "polymer";
const SLOTS: &str = "slots";

/// The most vertices a sculpted weapon body may have.
const SCULPT_VERTS: usize = 19_000;

/// How far a pistol grip rakes back (radians).
const GRIP_RAKE: f32 = 0.33;

/// The weapons' paints: name and colour.
pub const PAINTS: [(&str, [f32; 3]); 6] = [
    ("paint_ochre", [0.3, 0.25, 0.15]),
    ("paint_slate", [0.17, 0.19, 0.2]),
    ("paint_olive", [0.2, 0.21, 0.16]),
    ("paint_oxide", [0.24, 0.13, 0.1]),
    ("paint_cream", [0.34, 0.31, 0.25]),
    ("paint_navy", [0.12, 0.14, 0.18]),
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

    /// Where the bottom of [`Gun::pistol_grip`] at (`x`, `top`) is: (x, z).
    fn grip_base(&self, x: f32, top: f32) -> (f32, f32) {
        let p = Xf::turn(1, GRIP_RAKE).point([-0.1, 0.0, -5.65]);
        (x + p[0], top + p[2])
    }

    /// A domed screw head at `at`, facing out along axis `k` (1: the
    /// left side, +y; 2: the top).
    fn screw(&mut self, at: [f32; 3], k: usize) {
        self.turned(EDGE, &[[0.0, 0.0], [0.0, 0.2], [0.05, 0.2], [0.1, 0.12], [0.11, 0.0]], 10, &Xf::axis(k).then(&Xf::at(at)));
    }

    /// Meshes a sculpture into this gun, the grid as fine as the vertex
    /// budget allows (MD3 holds 32 surfaces of under 1000 vertices).
    fn sculpted(&mut self, s: &Sculpt) {
        let mut h = 0.12;
        loop {
            let meshes = s.mesh(h, TILE, None);
            let total: usize = meshes.values().map(|m| m.verts.len()).sum();
            if total <= SCULPT_VERTS || h > 0.4 {
                for (mat, m) in meshes {
                    self.put(&shader(&mat), m, &Xf::ID);
                }
                return;
            }
            h *= 1.1;
        }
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

/// A rounded ring standing round a surface of radius `r` at `x`, `w`
/// wide and `d` proud.
fn ring(x: f32, w: f32, r: f32, d: f32) -> Vec<[f32; 2]> {
    let c = (w * 0.3).min(d * 0.8);
    vec![[x - w * 0.5, r - 0.05], [x - w * 0.5, r + d - c], [x - w * 0.5 + c, r + d], [x + w * 0.5 - c, r + d], [x + w * 0.5, r + d - c], [x + w * 0.5, r - 0.05]]
}

/// A closed rod.
fn rod(x0: f32, x1: f32, r: f32) -> Vec<[f32; 2]> {
    vec![[x0, 0.0], [x0, r], [x1, r], [x1, 0.0]]
}

/// A rod with chamfered ends.
fn bar(x0: f32, x1: f32, r: f32, c: f32) -> Vec<[f32; 2]> {
    vec![[x0, 0.0], [x0, r - c], [x0 + c, r], [x1 - c, r], [x1, r - c], [x1, 0.0]]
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

/// The first-person weapon is drawn this many times its world size and as
/// many times farther off, so it looks the same as one at its mount but
/// the camera's near plane (4 units) cuts it at a quarter of the distance:
/// the receiver is in view, not sliced off. Its look is a narrower view
/// model field of view, as most modern shooters have.
pub const VIEW_SCALE: f32 = 2.5;

/// A first-person mount whose `tag_weapon` puts the grip at `at` (forward,
/// left, up from the eye), the muzzle turned a little in towards the
/// crosshair so the weapon's left side shows; animated by the frames of
/// [`HAND_FRAMES`]: the weapon's own kick, and the drop and raise.
fn hand(name: &str, at: [f32; 3], kick: Kick) -> Model {
    let pose = |back: f32, down: f32, pitch: f32, roll: f32| {
        // rest: nose up 0.04, turned in 0.17; then the kick's offsets
        let r = Xf::turn(0, roll).then(&Xf::turn(1, -0.04 + pitch)).then(&Xf::turn(2, 0.12));
        let s = VIEW_SCALE;
        Tag {
            origin: [s * (at[0] - back), s * at[1], s * (at[2] - down)],
            axis: [r.vector([s, 0.0, 0.0]), r.vector([0.0, s, 0.0]), r.vector([0.0, 0.0, s])],
        }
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

/// A pistol grip sculpted under the receiver at `x`, its top at `top`:
/// raked back, with finger grooves, a base plate, a trigger and a guard.
fn grip(s: &mut Sculpt, x: f32, top: f32) {
    let rake = Xf::turn(1, GRIP_RAKE).then(&Xf::at([x, 0.0, top]));
    s.add(POLYMER, Kind::RoundBox { h: [1.15, 0.7, 2.75], r: 0.55 }, &Xf::at([-0.1, 0.0, -2.6]).then(&rake), 0.5);
    for k in 0..3 {
        s.cut(Kind::Capsule { a: [0.0, -1.0, 0.0], b: [0.0, 1.0, 0.0], r: 0.2 }, &Xf::at([1.22, 0.0, -1.7 - 1.05 * k as f32]).then(&rake), 0.15);
    }
    s.add(PHOSPHATE, Kind::RoundBox { h: [1.3, 0.8, 0.22], r: 0.15 }, &Xf::at([-0.05, 0.0, -5.45]).then(&rake), 0.12);
    s.add(PHOSPHATE, Kind::Capsule { a: [x + 0.9, 0.0, top - 2.0], b: [x + 3.5, 0.0, top - 2.0], r: 0.17 }, &Xf::ID, 0.12);
    s.add(PHOSPHATE, Kind::Capsule { a: [x + 3.5, 0.0, top - 2.0], b: [x + 3.7, 0.0, top + 0.2], r: 0.17 }, &Xf::ID, 0.25);
    s.add(EDGE, Kind::Capsule { a: [x + 2.0, 0.0, top - 0.1], b: [x + 2.3, 0.0, top - 1.3], r: 0.13 }, &Xf::ID, 0.06);
}

/// Rings cut round the x axis at `place` (grooves in a barrel or a body).
fn grooves(s: &mut Sculpt, x0: f32, x1: f32, step: f32, big: f32, r: f32, place: &Xf) {
    let mut x = x0;
    while x <= x1 + 1e-3 {
        s.cut(Kind::Torus { x, big, r }, place, 0.06);
        x += step;
    }
}

/// Rivet Punch: a pneumatic breaching driver. A cast motor body rounded
/// at every corner, a domed rear cap, an intake on top with vents cut in
/// it, painted flanks, a collar, a tapered cylinder, and the striker in a
/// slotted sleeve; an air fitting under the grip and its braided hose.
fn rivet_punch() -> Weapon {
    let mut g = Gun::default();
    let mut s = Sculpt::default();
    let axis = Xf::at([0.0, 0.0, 1.3]);
    s.add(GUNMETAL, Kind::RoundBox { h: [4.6, 1.25, 1.45], r: 0.95 }, &Xf::at([0.0, 0.0, 1.3]), 0.0);
    s.add(PHOSPHATE, Kind::Ellipsoid { r: [1.5, 1.15, 1.35] }, &Xf::at([-4.5, 0.0, 1.3]), 0.6);
    s.add(PHOSPHATE, Kind::Capsule { a: [-3.0, 0.0, 2.85], b: [1.6, 0.0, 2.85], r: 0.55 }, &Xf::ID, 0.55);
    for k in 0..7 {
        s.cut(Kind::RoundBox { h: [0.09, 0.8, 0.3], r: 0.05 }, &Xf::at([-2.7 + 0.65 * k as f32, 0.0, 3.35]), 0.04);
    }
    s.paint("paint_ochre", Kind::RoundBox { h: [3.4, 2.0, 0.62], r: 0.0 }, &Xf::at([-0.3, 0.0, 1.2]));
    s.add(PHOSPHATE, Kind::Cyl { x0: 4.2, x1: 5.6, r: 1.2, e: 0.25 }, &axis, 0.35);
    s.add(GUNMETAL, Kind::Cone { x0: 5.4, x1: 8.6, r0: 0.98, r1: 0.78 }, &axis, 0.3);
    s.add(PHOSPHATE, Kind::Cyl { x0: 8.3, x1: 10.9, r: 0.98, e: 0.2 }, &axis, 0.25);
    s.cut(Kind::Cyl { x0: 9.1, x1: 11.5, r: 0.68, e: 0.0 }, &axis, 0.08);
    s.cut(Kind::RoundBox { h: [0.8, 1.3, 0.16], r: 0.1 }, &Xf::at([9.9, 0.0, 1.3]), 0.06);
    s.add(EDGE, Kind::Cyl { x0: 8.8, x1: 10.4, r: 0.36, e: 0.05 }, &axis, 0.1);
    s.add(EDGE, Kind::Cyl { x0: 10.2, x1: 11.05, r: 0.56, e: 0.16 }, &axis, 0.12);
    grip(&mut s, -1.5, 0.2);
    g.sculpted(&s);
    for p in [[-3.2, 1.25, 1.9], [2.6, 1.25, 1.9], [-3.2, 1.25, 0.7], [2.6, 1.25, 0.7]] {
        g.screw(p, 1);
    }
    g.turned(EDGE, &ring(4.9, 0.22, 1.2, 0.1), 32, &axis);
    g.glow_block("amber", [-5.98, -0.35, 1.8], [-5.9, 0.35, 1.95]);
    let (fx, fz) = g.grip_base(-1.5, 0.2);
    g.turned(BRASS, &[[-1.0, 0.0], [-1.0, 0.32], [-0.3, 0.32], [-0.2, 0.38], [0.0, 0.38], [0.0, 0.0]], 12, &Xf::axis(2).then(&Xf::at([fx, 0.0, fz])));
    g.cable(CABLE, &[[fx, 0.0, fz - 1.0], [fx - 0.5, 0.2, fz - 3.0], [fx - 2.0, 0.6, fz - 6.0], [fx - 4.0, 1.0, fz - 9.0]], 0.34);
    let muzzle = [11.1, 0.0, 1.3];
    Weapon {
        name: "rivet_punch",
        model: g.model("rivet_punch", &[("tag_flash", Tag::at(muzzle))]),
        barrel: None,
        muzzle,
        flash: "amber",
        hand: hand("rivet_punch", [5.0, -3.5, -2.6], Kick { back: -3.2, up: 0.0, pitch: -0.02, roll: 0.06, settle: [1.0, 0.55, 0.2, 0.05, 0.0, 0.0] }),
    }
}

/// Pulse Carbine: a compact carbine, cast and rounded. A receiver with a
/// raised spine and a sighting tube built into it, a painted lower and
/// magazine well, a power cell, a heavy fluted shroud, a finned cooling
/// sleeve on the barrel that spins while it fires, a ported brake with
/// the glow deep in its bore, a skeleton stock on a buffer tube.
fn pulse_carbine() -> Weapon {
    let mut g = Gun::default();
    let mut s = Sculpt::default();
    let bore = Xf::at([0.0, 0.0, 1.0]);
    s.add(GUNMETAL, Kind::RoundBox { h: [6.3, 0.9, 1.0], r: 0.45 }, &Xf::at([0.2, 0.0, 0.95]), 0.0);
    s.add(PHOSPHATE, Kind::Capsule { a: [-5.2, 0.0, 1.95], b: [5.4, 0.0, 1.95], r: 0.52 }, &Xf::ID, 0.55);
    // the sighting tube on the spine, a reticle in it
    s.add(PHOSPHATE, Kind::RoundBox { h: [1.2, 0.48, 0.42], r: 0.3 }, &Xf::at([-0.2, 0.0, 2.75]), 0.35);
    s.add("paint_slate", Kind::RoundBox { h: [3.0, 0.85, 0.9], r: 0.45 }, &Xf::at([-0.8, 0.0, -0.35]), 0.6);
    s.add("paint_slate", Kind::RoundBox { h: [1.6, 0.88, 0.8], r: 0.3 }, &Xf::at([2.2, 0.0, -1.3]), 0.45);
    let cell = Xf::turn(1, -0.12).then(&Xf::at([2.2, 0.0, -2.1]));
    s.add(POLYMER, Kind::RoundBox { h: [1.15, 0.62, 2.1], r: 0.35 }, &Xf::at([0.0, 0.0, -2.05]).then(&cell), 0.2);
    // the shroud: heavy, fluted along its sides, ringed
    s.add(GUNMETAL, Kind::Cyl { x0: 6.0, x1: 14.9, r: 1.08, e: 0.3 }, &bore, 0.7);
    for y in [-1.08, 1.08] {
        s.cut(Kind::Capsule { a: [7.2, y, 1.0], b: [13.6, y, 1.0], r: 0.26 }, &Xf::ID, 0.1);
    }
    grooves(&mut s, 7.4, 13.4, 1.0, 1.08, 0.12, &bore);
    s.add(PHOSPHATE, Kind::Cyl { x0: 14.5, x1: 15.15, r: 1.14, e: 0.18 }, &bore, 0.1);
    s.add(GUNMETAL, Kind::Cyl { x0: 15.0, x1: 19.8, r: 0.3, e: 0.0 }, &bore, 0.0);
    s.add(GUNMETAL, Kind::Cyl { x0: 19.4, x1: 21.8, r: 0.52, e: 0.14 }, &bore, 0.2);
    s.cut(Kind::Cyl { x0: 20.6, x1: 22.5, r: 0.18, e: 0.0 }, &bore, 0.04);
    for x in [20.0, 20.7] {
        s.cut(Kind::RoundBox { h: [0.13, 0.9, 0.2], r: 0.06 }, &Xf::at([x, 0.0, 1.0]), 0.04);
    }
    // the stock: a buffer tube, a skeleton frame, a butt
    s.add(PHOSPHATE, Kind::Cyl { x0: -12.6, x1: -5.8, r: 0.55, e: 0.1 }, &bore, 0.3);
    s.add(POLYMER, Kind::Capsule { a: [-13.2, 0.0, 1.35], b: [-7.0, 0.0, 1.45], r: 0.48 }, &Xf::ID, 0.3);
    s.add(POLYMER, Kind::Capsule { a: [-13.2, 0.0, -2.1], b: [-8.6, 0.0, -0.2], r: 0.48 }, &Xf::ID, 0.3);
    s.add(POLYMER, Kind::RoundBox { h: [0.4, 0.75, 2.2], r: 0.35 }, &Xf::at([-13.5, 0.0, -0.35]), 0.45);
    s.paint(GRIP, Kind::RoundBox { h: [0.6, 2.0, 3.0], r: 0.0 }, &Xf::at([-14.2, 0.0, -0.35]));
    s.add(EDGE, Kind::Capsule { a: [-4.8, 0.85, 1.3], b: [-4.1, 1.15, 1.3], r: 0.17 }, &Xf::ID, 0.1);
    grip(&mut s, -3.4, -1.2);
    g.sculpted(&s);
    for p in [[-5.2, 0.9, 0.45], [5.6, 0.9, 0.45], [-4.0, 0.86, -0.7], [1.0, 0.86, -0.7]] {
        g.screw(p, 1);
    }
    g.glowing("cyan", &[[-1.42, 0.0], [-1.42, 0.05]], 8, &Xf::at([0.0, 0.0, 2.8]));
    g.turned(GUNMETAL, &[[-1.41, 0.0], [-1.41, 0.26], [-1.38, 0.3], [-1.3, 0.3], [-1.3, 0.0]], 16, &Xf::at([0.0, 0.0, 2.8]));
    let mut lamp = Mesh::default();
    lamp.cuboid([-0.5, 0.6, -3.4], [-0.1, 0.65, -3.25], TILE);
    g.put(&glow("cyan"), lamp, &cell);
    g.glowing("cyan", &[[20.65, 0.13], [20.65, 0.0]], 10, &bore);
    let tag_barrel = [15.0, 0.0, 1.0];
    // the cooling sleeve that spins: fins, end rings, three steel bars
    let mut b = Gun::default();
    b.turned(GUNMETAL, &rod(0.0, 4.5, 0.4), 16, &Xf::ID);
    for k in 0..9 {
        let x = 0.45 + 0.42 * k as f32;
        b.turned(SOOT, &[[x, 0.4], [x, 0.56], [x + 0.06, 0.62], [x + 0.12, 0.62], [x + 0.18, 0.56], [x + 0.18, 0.4]], 16, &Xf::ID);
    }
    b.turned(PHOSPHATE, &bar(-0.05, 0.4, 0.68, 0.12), 16, &Xf::ID);
    b.turned(PHOSPHATE, &bar(4.15, 4.55, 0.68, 0.12), 16, &Xf::ID);
    for k in 0..3 {
        let place = Xf::turn(0, k as f32 * TAU / 3.0);
        b.turned(EDGE, &bar(0.4, 4.15, 0.08, 0.04), 8, &Xf::at([0.0, 0.0, 0.6]).then(&place));
    }
    let muzzle = [21.8, 0.0, 1.0];
    Weapon {
        name: "pulse_carbine",
        model: g.model("pulse_carbine", &[("tag_flash", Tag::at(muzzle)), ("tag_barrel", Tag::at(tag_barrel))]),
        barrel: Some(b.model("pulse_carbine_barrel", &[])),
        muzzle,
        flash: "cyan",
        hand: hand("pulse_carbine", [4.0, -3.4, -2.1], Kick { back: 1.1, up: 0.25, pitch: 0.035, roll: 0.02, settle: SNAP }),
    }
}

/// Scatter Coil: a coil shotgun. A heavy rounded receiver with a side
/// carrier of brass charge caps, a thick barrel cast together with the
/// painted capacitor tube under it, a perforated heat shield, copper
/// coil rings at the front, a heavy muzzle with a faint glow deep in the
/// bore, a ribbed pump, a skeleton stock.
fn scatter_coil() -> Weapon {
    let mut g = Gun::default();
    let mut s = Sculpt::default();
    let bore = Xf::at([0.0, 0.0, 1.35]);
    let under = Xf::at([0.0, 0.0, 0.15]);
    s.add(GUNMETAL, Kind::RoundBox { h: [5.2, 1.0, 1.25], r: 0.55 }, &Xf::at([-0.2, 0.0, 0.85]), 0.0);
    s.add(PHOSPHATE, Kind::RoundBox { h: [2.7, 0.25, 0.62], r: 0.2 }, &Xf::at([-1.5, 1.0, 0.72]), 0.2);
    s.add(GUNMETAL, Kind::Cyl { x0: 4.4, x1: 21.4, r: 0.6, e: 0.1 }, &bore, 0.5);
    s.add("paint_olive", Kind::Cyl { x0: 4.4, x1: 17.6, r: 0.55, e: 0.2 }, &under, 0.45);
    s.add(PHOSPHATE, Kind::RoundBox { h: [5.4, 0.48, 0.17], r: 0.12 }, &Xf::at([11.4, 0.0, 2.05]), 0.25);
    for k in 0..9 {
        s.cut(Kind::Cyl { x0: -0.5, x1: 0.5, r: 0.19, e: 0.0 }, &Xf::axis(2).then(&Xf::at([6.8 + 1.15 * k as f32, 0.0, 2.1])), 0.04);
    }
    s.add(GUNMETAL, Kind::Cyl { x0: 21.2, x1: 22.4, r: 0.74, e: 0.18 }, &bore, 0.15);
    s.cut(Kind::Cyl { x0: 21.0, x1: 23.0, r: 0.33, e: 0.0 }, &bore, 0.05);
    // the pump: ribbed
    s.add(POLYMER, Kind::RoundBox { h: [3.0, 0.9, 0.78], r: 0.45 }, &Xf::at([11.5, 0.0, 0.2]), 0.12);
    for k in 0..6 {
        let x = 9.3 + 0.85 * k as f32;
        s.cut(Kind::RoundBox { h: [0.1, 1.2, 0.22], r: 0.05 }, &Xf::at([x, 0.0, -0.55]), 0.05);
        for y in [-0.92, 0.92] {
            s.cut(Kind::RoundBox { h: [0.1, 0.12, 0.45], r: 0.05 }, &Xf::at([x, y, 0.25]), 0.05);
        }
    }
    // the stock: a heavy frame with a hole through it, a butt
    let tilt = Xf::turn(1, 0.17).then(&Xf::at([-10.6, 0.0, -0.6]));
    s.add(POLYMER, Kind::RoundBox { h: [5.0, 0.72, 1.55], r: 0.55 }, &tilt, 0.8);
    s.cut(Kind::Ellipsoid { r: [2.4, 2.0, 0.65] }, &Xf::at([-0.4, 0.0, -0.2]).then(&tilt), 0.25);
    s.add(POLYMER, Kind::RoundBox { h: [0.42, 0.8, 2.3], r: 0.35 }, &Xf::at([-15.9, 0.0, -1.1]), 0.4);
    s.paint(GRIP, Kind::RoundBox { h: [0.6, 2.0, 3.0], r: 0.0 }, &Xf::at([-16.6, 0.0, -1.1]));
    grip(&mut s, -3.6, -0.3);
    g.sculpted(&s);
    for k in 0..4 {
        let x = -3.5 + 1.25 * k as f32;
        g.turned(BRASS, &bar(0.0, 0.4, 0.27, 0.08), 12, &Xf::axis(1).then(&Xf::at([x, 1.2, 0.72])));
    }
    for p in [[-5.0, 1.0, 1.7], [4.4, 1.0, 1.7]] {
        g.screw(p, 1);
    }
    g.glowing("cyan", &[[21.05, 0.26], [21.05, 0.0]], 12, &bore);
    for k in 0..6 {
        g.turned(COPPER, &ring(18.4 + 0.45 * k as f32, 0.28, 0.6, 0.16), 24, &bore);
    }
    g.turned(EDGE, &rod(0.0, 0.16, 0.08), 8, &Xf::axis(2).then(&Xf::at([21.6, 0.0, 2.05])));
    let muzzle = [22.4, 0.0, 1.35];
    Weapon {
        name: "scatter_coil",
        model: g.model("scatter_coil", &[("tag_flash", Tag::at(muzzle))]),
        barrel: None,
        muzzle,
        flash: "cyan",
        hand: hand("scatter_coil", [4.0, -3.4, -2.2], Kick { back: 4.6, up: 1.4, pitch: 0.26, roll: 0.07, settle: SNAP }),
    }
}

/// Slag Lobber: a single-shot launcher for slag rounds. A big-bore barrel
/// with forged ribs and a heavy muzzle collar, the glow far down the bore,
/// a rounded receiver, a slag canister cast onto the left with bands and
/// a sight glass, ladder and post sights, a foregrip, a wire stock.
fn slag_lobber() -> Weapon {
    let mut g = Gun::default();
    let mut s = Sculpt::default();
    let bore = Xf::at([0.0, 0.0, 1.6]);
    let can = Xf::at([0.0, 1.75, 0.95]);
    s.add(GUNMETAL, Kind::RoundBox { h: [4.4, 1.1, 1.35], r: 0.6 }, &Xf::at([0.0, 0.0, 1.25]), 0.0);
    s.add(GUNMETAL, Kind::Cyl { x0: 3.4, x1: 15.0, r: 1.32, e: 0.3 }, &bore, 0.6);
    grooves(&mut s, 5.0, 11.4, 0.8, 1.32, 0.17, &bore);
    s.add(PHOSPHATE, Kind::Cyl { x0: 14.4, x1: 16.0, r: 1.55, e: 0.3 }, &bore, 0.2);
    s.cut(Kind::Cyl { x0: 11.6, x1: 17.0, r: 0.86, e: 0.0 }, &bore, 0.12);
    s.add(GUNMETAL, Kind::Capsule { a: [-3.0, 0.0, 0.0], b: [3.0, 0.0, 0.0], r: 0.74 }, &can, 0.35);
    s.add(PHOSPHATE, Kind::RoundBox { h: [0.8, 0.32, 0.12], r: 0.06 }, &Xf::at([1.6, 0.0, 2.92]), 0.1);
    s.add(PHOSPHATE, Kind::RoundBox { h: [0.1, 0.34, 0.5], r: 0.05 }, &Xf::at([1.5, 0.0, 3.45]), 0.06);
    s.add(PHOSPHATE, Kind::RoundBox { h: [0.5, 0.3, 0.2], r: 0.08 }, &Xf::at([14.1, 0.0, 3.05]), 0.15);
    s.add(EDGE, Kind::Capsule { a: [14.1, 0.0, 3.1], b: [14.1, 0.0, 3.55], r: 0.08 }, &Xf::ID, 0.04);
    s.add(POLYMER, Kind::RoundBox { h: [0.75, 0.6, 1.8], r: 0.5 }, &Xf::at([7.7, 0.0, -1.2]), 0.45);
    for y in [-0.7, 0.7] {
        s.add(PHOSPHATE, Kind::Capsule { a: [-4.2, y, 2.0], b: [-12.0, y, 1.5], r: 0.2 }, &Xf::ID, 0.2);
        s.add(PHOSPHATE, Kind::Capsule { a: [-4.2, y, 0.4], b: [-12.0, y, -1.9], r: 0.2 }, &Xf::ID, 0.2);
    }
    s.add(GRIP, Kind::RoundBox { h: [0.4, 1.0, 2.2], r: 0.35 }, &Xf::at([-12.2, 0.0, -0.25]), 0.3);
    grip(&mut s, -2.6, 0.0);
    g.sculpted(&s);
    g.glowing("molten", &[[11.65, 0.75], [11.65, 0.0]], 16, &bore);
    g.glow_block("molten", [-1.0, 2.47, 0.85], [0.6, 2.5, 1.05]);
    for x in [-1.6, 1.6] {
        g.turned(PHOSPHATE, &ring(x, 0.3, 0.74, 0.1), 24, &can);
    }
    for p in [[-3.6, 1.1, 2.0], [3.4, 1.1, 2.0]] {
        g.screw(p, 1);
    }
    let muzzle = [16.0, 0.0, 1.6];
    Weapon {
        name: "slag_lobber",
        model: g.model("slag_lobber", &[("tag_flash", Tag::at(muzzle))]),
        barrel: None,
        muzzle,
        flash: "molten",
        hand: hand("slag_lobber", [4.5, -3.6, -2.6], Kick { back: 3.8, up: 0.8, pitch: 0.19, roll: -0.06, settle: [1.0, 0.8, 0.55, 0.3, 0.12, 0.0] }),
    }
}

/// Arc Welder: an arc projector. A rounded housing with vents cut in its
/// flank and painted covers, a copper coil wound on a spine on top, a
/// tapered emitter with cooling grooves and, deep inside it, a ribbed
/// ceramic insulator and two electrodes; a gas tank cast under the
/// emitter with its bands, regulator and dial; the power cable behind.
fn arc_welder() -> Weapon {
    let mut g = Gun::default();
    let mut s = Sculpt::default();
    let axis = Xf::at([0.0, 0.0, 1.2]);
    let spine = Xf::at([0.0, 0.0, 2.65]);
    let tank = Xf::at([0.0, 0.0, -0.55]);
    s.add(GUNMETAL, Kind::RoundBox { h: [4.8, 1.05, 1.4], r: 0.7 }, &Xf::at([-1.2, 0.0, 1.2]), 0.0);
    s.paint("paint_cream", Kind::RoundBox { h: [3.0, 2.0, 0.75], r: 0.0 }, &Xf::at([-0.6, 0.0, 1.2]));
    for k in 0..6 {
        s.cut(Kind::RoundBox { h: [0.11, 0.3, 0.55], r: 0.06 }, &Xf::at([-5.0 + 0.48 * k as f32, 1.05, 1.25]), 0.04);
    }
    s.add(PHOSPHATE, Kind::Capsule { a: [-4.2, 0.0, 0.0], b: [2.2, 0.0, 0.0], r: 0.45 }, &spine, 0.45);
    s.add(COPPER, Kind::Cyl { x0: -3.2, x1: 1.0, r: 0.56, e: 0.12 }, &spine, 0.08);
    grooves(&mut s, -2.8, 0.6, 0.4, 0.56, 0.07, &spine);
    s.add(GUNMETAL, Kind::Cone { x0: 3.4, x1: 10.9, r0: 1.08, r1: 0.92 }, &axis, 0.55);
    grooves(&mut s, 4.6, 7.4, 0.7, 1.02, 0.12, &axis);
    s.add(PHOSPHATE, Kind::Cyl { x0: 10.4, x1: 11.15, r: 1.0, e: 0.18 }, &axis, 0.1);
    s.cut(Kind::Cyl { x0: 9.4, x1: 12.0, r: 0.72, e: 0.0 }, &axis, 0.08);
    s.add(GUNMETAL, Kind::Capsule { a: [4.3, 0.0, 0.0], b: [10.2, 0.0, 0.0], r: 0.55 }, &tank, 0.4);
    s.add(POLYMER, Kind::Cone { x0: -7.6, x1: -5.8, r0: 0.5, r1: 0.72 }, &Xf::at([0.0, 0.0, 0.8]), 0.3);
    grip(&mut s, -2.8, -0.2);
    g.sculpted(&s);
    let mut ribs = vec![[9.4, 0.0], [9.4, 0.5]];
    for k in 0..2 {
        let x = 9.45 + 0.35 * k as f32;
        ribs.extend([[x, 0.58], [x + 0.15, 0.58], [x + 0.2, 0.5], [x + 0.35, 0.5]]);
    }
    ribs.push([10.15, 0.0]);
    g.turned(CERAMIC, &ribs, 20, &axis);
    for y in [-0.25, 0.25] {
        let rod_at = Xf::at([0.0, y, 0.0]).then(&axis);
        g.turned(COPPER, &bar(10.1, 10.75, 0.09, 0.02), 8, &rod_at);
        g.turned(EDGE, &[[10.75, 0.0], [10.75, 0.1], [10.95, 0.03], [11.0, 0.0]], 8, &rod_at);
    }
    g.glowing("violet", &[[10.85, 0.0], [10.85, 0.08], [11.0, 0.04], [11.05, 0.0]], 8, &axis);
    g.turned(BRASS, &rod(3.4, 4.4, 0.26), 12, &tank);
    for x in [5.2, 9.0] {
        g.turned(EDGE, &ring(x, 0.28, 0.55, 0.07), 24, &tank);
    }
    let dial = Xf::axis(1).then(&Xf::at([3.9, 0.25, -0.55]));
    g.turned(EDGE, &bar(0.0, 0.25, 0.34, 0.08), 16, &dial);
    g.turned(CERAMIC, &[[0.26, 0.28], [0.26, 0.0]], 16, &dial);
    g.cable(CABLE, &[[-7.5, 0.0, 0.8], [-8.6, 0.0, 0.4], [-9.4, 0.3, -1.8], [-9.0, 0.8, -5.0], [-8.0, 1.2, -8.0]], 0.42);
    for p in [[-5.6, 1.05, 2.1], [2.8, 1.05, 2.1], [2.8, 1.05, 0.3]] {
        g.screw(p, 1);
    }
    let muzzle = [11.2, 0.0, 1.2];
    Weapon {
        name: "arc_welder",
        model: g.model("arc_welder", &[("tag_flash", Tag::at(muzzle))]),
        barrel: None,
        muzzle,
        flash: "violet",
        hand: hand("arc_welder", [4.0, -3.3, -2.0], Kick { back: 0.5, up: 0.15, pitch: 0.01, roll: 0.015, settle: [1.0, -0.6, 0.8, -0.4, 0.3, 0.0] }),
    }
}

/// Coil Lance: a long rifle with a coil accelerator. A rounded receiver
/// with painted flanks, a long shroud with windows cut through it onto the
/// copper coils and the glowing charge core, a heavy muzzle block, a
/// skeleton precision stock with a cheek riser, a charge cell, and a slim
/// scope on rings.
fn coil_lance() -> Weapon {
    let mut g = Gun::default();
    let mut s = Sculpt::default();
    let bore = Xf::at([0.0, 0.0, 1.1]);
    s.add(GUNMETAL, Kind::RoundBox { h: [7.1, 0.95, 1.15], r: 0.5 }, &Xf::at([0.1, 0.0, 0.8]), 0.0);
    s.paint("paint_navy", Kind::RoundBox { h: [6.0, 2.0, 0.55], r: 0.0 }, &Xf::at([0.0, 0.0, 0.8]));
    s.add(GUNMETAL, Kind::RoundBox { h: [10.1, 0.95, 1.15], r: 0.55 }, &Xf::at([17.1, 0.0, 0.85]), 0.45);
    for k in 0..7 {
        s.cut(Kind::RoundBox { h: [0.85, 1.3, 0.42], r: 0.2 }, &Xf::at([9.4 + 2.5 * k as f32, 0.0, 1.0]), 0.1);
    }
    for k in 0..7 {
        let x = 9.4 + 2.5 * k as f32;
        for j in 0..3 {
            s.add(COPPER, Kind::Torus { x: x - 0.5 + 0.5 * j as f32, big: 0.5, r: 0.17 }, &bore, 0.02);
        }
    }
    s.add(PHOSPHATE, Kind::RoundBox { h: [0.75, 1.08, 1.3], r: 0.35 }, &Xf::at([27.6, 0.0, 0.85]), 0.3);
    s.cut(Kind::Cyl { x0: 27.6, x1: 29.0, r: 0.26, e: 0.0 }, &bore, 0.06);
    // the stock: top and bottom bars, a butt, a cheek riser
    s.add("paint_navy", Kind::Capsule { a: [-18.0, 0.0, 1.3], b: [-6.8, 0.0, 1.4], r: 0.55 }, &Xf::ID, 0.4);
    s.add("paint_navy", Kind::Capsule { a: [-18.0, 0.0, -2.4], b: [-8.6, 0.0, -0.4], r: 0.6 }, &Xf::ID, 0.4);
    s.add("paint_navy", Kind::RoundBox { h: [0.45, 0.8, 2.2], r: 0.38 }, &Xf::at([-18.3, 0.0, -0.5]), 0.45);
    s.paint(GRIP, Kind::RoundBox { h: [0.6, 2.0, 3.0], r: 0.0 }, &Xf::at([-19.0, 0.0, -0.5]));
    s.add(POLYMER, Kind::RoundBox { h: [3.0, 0.55, 0.32], r: 0.28 }, &Xf::at([-13.0, 0.0, 2.3]), 0.35);
    s.add(POLYMER, Kind::RoundBox { h: [1.3, 0.6, 1.4], r: 0.35 }, &Xf::at([1.9, 0.0, -1.55]), 0.3);
    // the scope rings and mounts
    for x in [-2.5, 1.3] {
        s.add(PHOSPHATE, Kind::RoundBox { h: [0.28, 0.4, 0.5], r: 0.12 }, &Xf::at([x, 0.0, 2.4]), 0.15);
    }
    grip(&mut s, -3.6, -0.3);
    g.sculpted(&s);
    let mut core = Mesh::default();
    core.lathe(&rod(8.0, 27.0, 0.24), 12, TILE);
    g.put(CHARGE, core, &bore);
    let mut front = Mesh::default();
    front.lathe(&[[28.0, 0.2], [28.0, 0.0]], 12, TILE);
    g.put(CHARGE, front, &bore);
    let mut window = Mesh::default();
    window.cuboid([-0.4, 0.98, -1.9], [0.6, 1.02, -1.7], TILE);
    g.put(CHARGE, window, &Xf::at([1.9, -0.39, 0.0]));
    let scope = Xf::at([0.0, 0.0, 3.3]);
    for x in [-2.5, 1.3] {
        g.turned(PHOSPHATE, &ring(x, 0.5, 0.38, 0.12), 24, &scope);
    }
    g.turned(GUNMETAL, &[[-5.6, 0.0], [-5.6, 0.52], [-4.2, 0.52], [-3.5, 0.38], [2.2, 0.38], [3.3, 0.6], [4.8, 0.6], [4.8, 0.0]], 24, &scope);
    let mut eyepiece = Mesh::default();
    eyepiece.lathe(&[[-5.62, 0.0], [-5.62, 0.4]], 16, TILE);
    g.put(CHARGE, eyepiece, &scope);
    g.turned(EDGE, &bar(0.0, 0.45, 0.24, 0.08), 16, &Xf::axis(2).then(&Xf::at([-0.6, 0.0, 3.62])));
    g.turned(EDGE, &bar(0.0, 0.45, 0.24, 0.08), 16, &Xf::axis(1).then(&Xf::at([-0.6, 0.34, 3.3])));
    for p in [[-6.4, 0.95, 0.3], [6.6, 0.95, 0.3], [-6.4, 0.95, 1.4], [6.6, 0.95, 1.4]] {
        g.screw(p, 1);
    }
    let muzzle = [28.4, 0.0, 1.1];
    Weapon {
        name: "coil_lance",
        model: g.model("coil_lance", &[("tag_flash", Tag::at(muzzle))]),
        barrel: None,
        muzzle,
        flash: "amber",
        hand: hand("coil_lance", [3.5, -3.4, -3.4], Kick { back: 5.5, up: 1.2, pitch: 0.2, roll: 0.04, settle: [1.0, 0.86, 0.64, 0.4, 0.17, 0.0] }),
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
    ((fbm(u, v, 24, 4, seed) - 0.74) * 16.0).clamp(0.0, 1.0)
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
            orm(1.0 - 0.3 * chips(u, v, seed), 0.6 + 0.1 * grime(u, v) - 0.25 * w, if w > 0.5 { 1.0 } else { 0.0 })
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
    // a slot: a rounded rectangle, 4 along u by 8 across v a repeat
    let slot = |u: f32, v: f32| {
        let (x, y) = (((u * 4.0).fract() - 0.5).abs(), ((v * 8.0).fract() - 0.5).abs());
        let d = ((x - 0.3).max(0.0).powi(2) + (y - 0.1).max(0.0).powi(2)).sqrt();
        ((0.06 - d) * 60.0).clamp(0.0, 1.0)
    };
    vec![
        Material {
            name: GUNMETAL,
            albedo: Rgba::from_fn(size, size, |u, v| {
                let k = 0.85 + 0.15 * brushed(u, v, 11) + 0.4 * scratches(u, v, 12);
                rgb([0.2, 0.205, 0.22], k)
            }),
            normal: normal_map(size, size, 1.5, |u, v| brushed(u, v, 11) * 0.02 - scratches(u, v, 12) * 0.03),
            orm: Rgba::from_fn(size, size, |u, v| orm(1.0, 0.3 + 0.12 * fbm(u, v, 4, 3, 13) - 0.08 * scratches(u, v, 12), 1.0)),
        },
        Material {
            name: EDGE,
            albedo: Rgba::from_fn(size, size, |u, v| rgb([0.42, 0.42, 0.43], 0.85 + 0.15 * brushed(u, v, 21))),
            normal: normal_map(size, size, 1.5, |u, v| brushed(u, v, 21) * 0.02 - scratches(u, v, 22) * 0.03),
            orm: Rgba::from_fn(size, size, |u, v| orm(1.0, 0.34 + 0.1 * fbm(u, v, 4, 3, 23), 1.0)),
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
                rgb(mix([0.42, 0.24, 0.15], [0.22, 0.33, 0.28], patina), 0.55 + 0.35 * w)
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
            name: PHOSPHATE,
            albedo: Rgba::from_fn(size, size, |u, v| {
                let k = 0.88 + 0.12 * fbm(u, v, 64, 2, 91) + 0.25 * scratches(u, v, 92);
                rgb([0.17, 0.175, 0.17], k)
            }),
            normal: normal_map(size, size, 1.5, |u, v| fbm(u, v, 96, 2, 91) * 0.03 - scratches(u, v, 92) * 0.02),
            orm: Rgba::from_fn(size, size, |u, v| orm(1.0, 0.58 - 0.2 * scratches(u, v, 92) + 0.06 * fbm(u, v, 4, 3, 93), 1.0)),
        },
        Material {
            name: POLYMER,
            albedo: Rgba::from_fn(size, size, |u, v| rgb([0.065, 0.066, 0.07], 0.9 + 0.2 * value(u, v, 128, 101))),
            normal: normal_map(size, size, 2.0, |u, v| value(u, v, 128, 101) * 0.04 + fbm(u, v, 3, 2, 102) * 0.02),
            orm: Rgba::from_fn(size, size, |u, v| orm(1.0, 0.6 + 0.08 * value(u, v, 128, 101), 0.0)),
        },
        Material {
            name: SLOTS,
            albedo: Rgba::from_fn(size, size, |u, v| rgb([0.13, 0.135, 0.13], (0.88 + 0.12 * fbm(u, v, 64, 2, 111)) * (1.0 - 0.92 * slot(u, v)))),
            normal: normal_map(size, size, 5.0, |u, v| -slot(u, v) * 0.15),
            orm: Rgba::from_fn(size, size, |u, v| orm(1.0 - 0.85 * slot(u, v), 0.55, 1.0)),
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
            assert!(tris > 800 && tris < 45_000, "{}: {tris} triangles", weapon.name);
            // MD3_MAX_SURFACES
            assert!(weapon.model.surfaces.len() <= 32, "{}: {} surfaces", weapon.name, weapon.model.surfaces.len());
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
        let mut tube = Mesh::default();
        tube.tube(&[[0.0, 0.0, 0.0], [5.0, 0.0, 0.0]], 0.5, 8, 8.0);
        check(&tube, [2.5, 0.0, 0.0]);
    }

    #[test]
    fn every_material_has_its_maps() {
        let m = materials(8);
        assert_eq!(m.len(), 12 + PAINTS.len());
        for mat in &m {
            for img in [&mat.albedo, &mat.normal, &mat.orm] {
                assert_eq!((img.width, img.height), (8, 8), "{}", mat.name);
            }
        }
        let script = shader_script();
        assert!(script.contains("models/fv/gun/paint_ochre\n{") && script.contains("map models/fv/gun/copper.tga"));
    }
}
