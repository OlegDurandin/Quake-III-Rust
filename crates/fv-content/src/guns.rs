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
const CABLE: &str = "cable";
const SOOT: &str = "soot";
const PHOSPHATE: &str = "phosphate";
const POLYMER: &str = "polymer";
const SLOTS: &str = "slots";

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

    /// A polymer pistol grip under the receiver at `x`, its top at `top`,
    /// raked back 19°, with a finger swell, a base plate, a trigger blade
    /// and a flat trigger guard in front of it.
    fn pistol_grip(&mut self, x: f32, top: f32) {
        let rake = Xf::turn(1, GRIP_RAKE).then(&Xf::at([x, 0.0, top]));
        self.block_at(POLYMER, [-1.25, -0.72, -5.4], [1.1, 0.72, 0.1], 0.4, &rake);
        self.block_at(POLYMER, [0.95, -0.62, -2.4], [1.42, 0.62, -1.3], 0.2, &rake);
        self.block_at(PHOSPHATE, [-1.35, -0.78, -5.65], [1.2, 0.78, -5.25], 0.1, &rake);
        let blade = Xf::turn(1, -0.25).then(&Xf::at([x + 2.0, 0.0, top - 0.1]));
        self.block_at(EDGE, [-0.14, -0.14, -1.3], [0.14, 0.14, 0.0], 0.05, &blade);
        self.block(PHOSPHATE, [x + 0.9, -0.24, top - 2.0], [x + 3.7, 0.24, top - 1.76], 0.06);
        self.block(PHOSPHATE, [x + 3.45, -0.24, top - 2.0], [x + 3.7, 0.24, top + 0.05], 0.06);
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

    /// A low accessory rail along the top from `x0` to `x1`, its base at
    /// `z`, `w` half wide: a base and shallow cross teeth every 0.6.
    fn rail(&mut self, x0: f32, x1: f32, z: f32, w: f32) {
        self.block(PHOSPHATE, [x0, -w, z - 0.05], [x1, w, z + 0.14], 0.04);
        let mut x = x0 + 0.2;
        while x + 0.3 <= x1 {
            self.block(PHOSPHATE, [x, -w - 0.04, z + 0.12], [x + 0.3, w + 0.04, z + 0.24], 0.03);
            x += 0.6;
        }
    }

    /// A slab of material `mat`: the convex outline `pts` (x, z), in order,
    /// `w` either side of the middle.
    fn prism(&mut self, mat: &str, pts: &[[f32; 2]], w: f32) {
        let mut m = Mesh::default();
        let n = pts.len();
        let c = pts.iter().fold([0.0, 0.0], |a, p| [a[0] + p[0] / n as f32, a[1] + p[1] / n as f32]);
        for (y, side) in [(w, 1.0f32), (-w, -1.0)] {
            let face: Vec<[f32; 3]> = pts.iter().map(|p| [p[0], y, p[1]]).collect();
            m.facet(&face, [0.0, side, 0.0], TILE);
        }
        for i in 0..n {
            let (a, b) = (pts[i], pts[(i + 1) % n]);
            let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
            let l = (dx * dx + dz * dz).sqrt().max(1e-6);
            let mut nn = [dz / l, 0.0, -dx / l];
            let mid = [(a[0] + b[0]) * 0.5 - c[0], (a[1] + b[1]) * 0.5 - c[1]];
            if nn[0] * mid[0] + nn[2] * mid[1] < 0.0 {
                nn = [-nn[0], 0.0, -nn[2]];
            }
            m.facet(&[[a[0], -w, a[1]], [b[0], -w, b[1]], [b[0], w, b[1]], [a[0], w, a[1]]], nn, TILE);
        }
        self.put(&shader(mat), m, &Xf::ID);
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

/// Rivet Punch: a pneumatic breaching driver. A squared motor housing with
/// painted side covers and cooling fins, a steel cylinder, the driver rod
/// and its striker head inside a bolted guard cage, an air fitting under
/// the grip and its braided hose running back.
fn rivet_punch() -> Weapon {
    let mut g = Gun::default();
    let axis = Xf::at([0.0, 0.0, 1.3]);
    g.block(PHOSPHATE, [-5.0, -1.05, -0.2], [5.2, 1.05, 2.8], 0.3);
    for y in [1.0, -1.12] {
        g.block("paint_ochre", [-4.2, y, 0.3], [3.6, y + 0.12, 2.3], 0.08);
    }
    for k in 0..12 {
        let x = -3.6 + 0.6 * k as f32;
        g.block(GUNMETAL, [x, -0.75, 2.74], [x + 0.14, 0.75, 2.98], 0.03);
    }
    g.turned(GUNMETAL, &bar(-5.9, -4.9, 0.95, 0.12), 20, &axis);
    g.turned(SOOT, &[[-5.95, 0.0], [-5.95, 0.45], [-5.85, 0.45], [-5.85, 0.0]], 16, &axis);
    // the cylinder, the driver rod and the striker head
    g.turned(GUNMETAL, &bar(5.1, 8.6, 0.85, 0.1), 24, &axis);
    g.turned(PHOSPHATE, &band(5.4, 5.9, 0.85, 0.1), 24, &axis);
    g.turned(PHOSPHATE, &band(7.6, 8.0, 0.85, 0.1), 24, &axis);
    g.turned(EDGE, &rod(8.5, 10.4, 0.36), 16, &axis);
    g.turned(EDGE, &[[10.2, 0.0], [10.2, 0.55], [10.9, 0.55], [11.1, 0.4], [11.1, 0.0]], 20, &axis);
    // the guard sleeve round the driver, open at the front
    g.turned(PHOSPHATE, &[[8.4, 0.0], [8.4, 0.92], [10.6, 0.92], [10.9, 0.8], [10.9, 0.68], [9.0, 0.68], [9.0, 0.0]], 24, &axis);
    g.turned(SOOT, &band(9.2, 9.5, 0.92, 0.06), 24, &axis);
    for p in [[-3.6, 1.12, 0.7], [2.9, 1.12, 0.7], [-3.6, 1.12, 1.9], [2.9, 1.12, 1.9]] {
        g.screw(p, 1);
    }
    g.glow_block("amber", [-5.05, -0.5, 2.3], [-4.98, -0.2, 2.45]);
    g.pistol_grip(-1.5, -0.2);
    let (fx, fz) = g.grip_base(-1.5, -0.2);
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

/// Pulse Carbine: a compact carbine. A phosphated upper with a low rail
/// and a closed reflex sight, a painted lower, a power cell raked forward
/// in its well, a squared handguard with slotted side panels, a finned
/// cooling sleeve on the barrel that spins while it fires, a ported
/// muzzle brake with the glow deep in its bore, a stock on a buffer tube.
fn pulse_carbine() -> Weapon {
    let mut g = Gun::default();
    let bore = Xf::at([0.0, 0.0, 1.0]);
    g.block(PHOSPHATE, [-6.0, -0.85, 0.1], [6.5, 0.85, 1.9], 0.12);
    g.block("paint_slate", [-5.4, -0.8, -1.2], [3.9, 0.8, 0.15], 0.15);
    g.block("paint_slate", [0.7, -0.86, -2.2], [3.7, 0.86, -1.0], 0.12);
    let cell = Xf::turn(1, -0.12).then(&Xf::at([2.2, 0.0, -2.1]));
    g.block_at(POLYMER, [-1.2, -0.62, -4.2], [1.2, 0.62, 0.1], 0.2, &cell);
    g.block_at(PHOSPHATE, [-1.3, -0.68, -4.5], [1.3, 0.68, -4.1], 0.08, &cell);
    let mut lamp = Mesh::default();
    lamp.cuboid([-0.5, 0.6, -3.4], [-0.1, 0.65, -3.25], TILE);
    g.put(&glow("cyan"), lamp, &cell);
    // the left side: the port cover, the charging handle, screws
    g.block(GUNMETAL, [-1.6, 0.84, 0.55], [2.6, 0.92, 1.4], 0.04);
    g.block(EDGE, [-5.0, 0.85, 1.1], [-4.1, 1.15, 1.45], 0.07);
    for p in [[-5.2, 0.86, 0.45], [5.6, 0.86, 0.45], [-4.0, 0.81, -0.7], [3.0, 0.81, -0.7]] {
        g.screw(p, 1);
    }
    g.rail(-5.8, 6.4, 1.9, 0.5);
    // the handguard: squared, slotted side panels, a short rail on top
    g.block(PHOSPHATE, [6.3, -0.95, -0.2], [15.0, 0.95, 1.95], 0.38);
    for y in [0.92, -0.99] {
        g.block(SLOTS, [7.2, y, 0.2], [14.2, y + 0.07, 1.45], 0.02);
    }
    g.rail(6.6, 9.4, 1.95, 0.5);
    g.turned(GUNMETAL, &rod(15.0, 19.8, 0.3), 12, &bore);
    // the muzzle brake: ports, and the glow a long way down its bore
    g.turned(
        GUNMETAL,
        &[
            [19.5, 0.0],
            [19.5, 0.46],
            [20.0, 0.46],
            [20.0, 0.36],
            [20.3, 0.36],
            [20.3, 0.46],
            [20.7, 0.46],
            [20.7, 0.36],
            [21.0, 0.36],
            [21.0, 0.46],
            [21.8, 0.46],
            [21.8, 0.17],
            [20.6, 0.17],
            [20.6, 0.0],
        ],
        16,
        &bore,
    );
    g.glowing("cyan", &[[20.65, 0.12], [20.65, 0.0]], 10, &bore);
    // the stock on its buffer tube, a rubber pad
    g.turned(PHOSPHATE, &bar(-12.6, -6.0, 0.55, 0.08), 16, &bore);
    g.prism(POLYMER, &[[-9.0, 1.7], [-13.4, 1.7], [-13.4, -2.6], [-12.2, -2.6], [-9.0, -0.4]], 0.72);
    g.block(GRIP, [-14.0, -0.78, -2.7], [-13.35, 0.78, 1.8], 0.2);
    // the reflex sight: a mount, a closed hood, a faint reticle
    g.block(GUNMETAL, [-1.2, -0.42, 2.15], [0.9, 0.42, 2.35], 0.05);
    for y in [-0.46, 0.36] {
        g.block(PHOSPHATE, [-1.0, y, 2.35], [0.8, y + 0.1, 3.05], 0.04);
    }
    g.block(PHOSPHATE, [-1.0, -0.46, 2.98], [0.8, 0.46, 3.15], 0.06);
    g.block(EDGE, [-0.4, 0.46, 2.5], [0.0, 0.56, 2.8], 0.03);
    g.glow_block("cyan", [0.6, -0.025, 2.7], [0.64, 0.025, 2.75]);
    // a low folding front sight
    g.block(PHOSPHATE, [13.6, -0.35, 2.35], [14.4, 0.35, 2.6], 0.05);
    g.pistol_grip(-3.4, -1.2);
    let tag_barrel = [15.0, 0.0, 1.0];
    // the cooling sleeve that spins: fins, end rings, three steel bars
    let mut b = Gun::default();
    b.turned(GUNMETAL, &rod(0.0, 4.5, 0.4), 16, &Xf::ID);
    for k in 0..9 {
        let x = 0.45 + 0.42 * k as f32;
        b.turned(SOOT, &bar(x, x + 0.16, 0.6, 0.03), 16, &Xf::ID);
    }
    b.turned(PHOSPHATE, &bar(-0.05, 0.4, 0.66, 0.06), 16, &Xf::ID);
    b.turned(PHOSPHATE, &bar(4.15, 4.55, 0.66, 0.06), 16, &Xf::ID);
    for k in 0..3 {
        let mut bar_m = Mesh::default();
        bar_m.cuboid([0.4, -0.07, 0.56], [4.15, 0.07, 0.66], TILE);
        b.put(&shader(EDGE), bar_m, &Xf::turn(0, k as f32 * TAU / 3.0));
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

/// Scatter Coil: a coil shotgun. A phosphated receiver with a side carrier
/// of brass charge caps, a ribbed barrel under a slotted heat shield, a
/// painted capacitor tube under it, a ridged forend, a finned choke and a
/// steel muzzle with a faint glow deep in the bore, a polymer stock.
fn scatter_coil() -> Weapon {
    let mut g = Gun::default();
    let bore = Xf::at([0.0, 0.0, 1.3]);
    let under = Xf::at([0.0, 0.0, 0.1]);
    g.block(PHOSPHATE, [-5.5, -0.9, -0.3], [5.0, 0.9, 2.0], 0.15);
    g.block(GUNMETAL, [-2.0, -0.6, -0.36], [3.0, 0.6, -0.25], 0.03);
    g.block(PHOSPHATE, [-4.2, 0.88, 0.1], [1.2, 1.05, 1.35], 0.06);
    for k in 0..4 {
        let x = -3.5 + 1.25 * k as f32;
        g.turned(BRASS, &bar(0.0, 0.4, 0.27, 0.05), 12, &Xf::axis(1).then(&Xf::at([x, 1.04, 0.72])));
    }
    for p in [[-5.0, 0.91, 1.6], [4.5, 0.91, 1.6]] {
        g.screw(p, 1);
    }
    g.turned(GUNMETAL, &rod(5.0, 21.8, 0.46), 16, &bore);
    g.block(PHOSPHATE, [5.0, -0.18, 1.74], [21.4, 0.18, 1.9], 0.04);
    g.turned(SLOTS, &[[6.0, 0.62], [16.8, 0.62]], 12, &bore);
    g.turned("paint_olive", &[[5.0, 0.0], [5.0, 0.52], [17.5, 0.52], [17.5, 0.0]], 16, &under);
    g.turned(PHOSPHATE, &bar(17.4, 18.0, 0.5, 0.08), 16, &under);
    g.block(PHOSPHATE, [16.8, -0.66, -0.5], [17.6, 0.66, 1.95], 0.1);
    for k in 0..6 {
        let x = 19.2 + 0.4 * k as f32;
        g.turned(SOOT, &bar(x, x + 0.18, 0.66, 0.03), 16, &bore);
    }
    g.turned(GUNMETAL, &[[21.7, 0.0], [21.7, 0.58], [22.4, 0.58], [22.4, 0.3], [21.0, 0.3], [21.0, 0.0]], 16, &bore);
    g.glowing("cyan", &[[21.05, 0.22], [21.05, 0.0]], 12, &bore);
    g.turned(EDGE, &rod(0.0, 0.16, 0.07), 8, &Xf::axis(2).then(&Xf::at([21.0, 0.0, 1.88])));
    // the forend: a polymer slide with grip ridges
    g.block(POLYMER, [8.5, -0.82, -0.62], [14.5, 0.82, 0.86], 0.32);
    for k in 0..7 {
        let x = 9.0 + 0.8 * k as f32;
        g.block(POLYMER, [x, -0.9, -0.45], [x + 0.32, 0.9, 0.7], 0.1);
    }
    // the stock, its rubber pad, the grip
    g.prism(POLYMER, &[[-5.5, 1.85], [-15.2, 1.3], [-16.0, 1.0], [-16.0, -3.2], [-15.2, -3.4], [-6.2, -0.5]], 0.74);
    g.block(GRIP, [-16.6, -0.8, -3.45], [-15.95, 0.8, 1.35], 0.2);
    g.pistol_grip(-3.6, -0.3);
    let muzzle = [22.4, 0.0, 1.3];
    Weapon {
        name: "scatter_coil",
        model: g.model("scatter_coil", &[("tag_flash", Tag::at(muzzle))]),
        barrel: None,
        muzzle,
        flash: "cyan",
        hand: hand("scatter_coil", [4.0, -3.4, -2.2], Kick { back: 4.6, up: 1.4, pitch: 0.26, roll: 0.07, settle: SNAP }),
    }
}

/// Slag Lobber: a single-shot launcher for slag rounds. A big-bore steel
/// barrel under a perforated heat shroud, the glow far down the bore, a
/// phosphated receiver, a ladder sight, a slag canister clamped on the
/// left with a sight glass, a vertical foregrip, a folding wire stock.
fn slag_lobber() -> Weapon {
    let mut g = Gun::default();
    let bore = Xf::at([0.0, 0.0, 1.6]);
    g.block(PHOSPHATE, [-4.5, -1.0, 0.0], [4.2, 1.0, 2.5], 0.18);
    g.turned(GUNMETAL, &[[4.0, 0.0], [4.0, 1.1], [15.4, 1.1], [15.4, 0.82], [12.0, 0.82], [12.0, 0.0]], 24, &bore);
    g.turned(SLOTS, &[[5.4, 1.42], [13.0, 1.42]], 24, &bore);
    for x in [5.0, 13.0] {
        g.turned(PHOSPHATE, &band(x, x + 0.45, 1.1, 0.4), 24, &bore);
    }
    g.turned(GUNMETAL, &[[14.9, 1.05], [14.9, 1.3], [16.0, 1.3], [16.0, 0.82], [15.4, 0.82]], 24, &bore);
    g.glowing("molten", &[[12.05, 0.7], [12.05, 0.0]], 16, &bore);
    // the ladder sight and the front post
    g.block(PHOSPHATE, [0.8, -0.32, 2.5], [2.4, 0.32, 2.75], 0.05);
    g.block(PHOSPHATE, [1.4, -0.36, 2.75], [1.6, 0.36, 3.7], 0.04);
    g.block(EDGE, [1.38, -0.25, 3.3], [1.62, 0.25, 3.42], 0.02);
    g.block(PHOSPHATE, [13.6, -0.3, 2.95], [14.6, 0.3, 3.2], 0.05);
    g.block(EDGE, [14.0, -0.07, 3.2], [14.2, 0.07, 3.6], 0.02);
    // the canister on the left: clamps, sight glass
    let can = Xf::at([0.0, 1.85, 1.0]);
    g.turned(GUNMETAL, &capsule(-3.2, 3.2, 0.72), 20, &can);
    for x in [-2.0, 1.0] {
        g.block(EDGE, [x, 0.95, 0.7], [x + 0.5, 1.3, 1.3], 0.06);
        g.turned(PHOSPHATE, &band(x, x + 0.5, 0.72, 0.05), 20, &can);
    }
    g.glow_block("molten", [-1.2, 2.53, 0.9], [0.6, 2.58, 1.1]);
    g.block(EDGE, [-4.4, 1.0, 1.3], [-3.2, 1.25, 1.7], 0.06);
    for p in [[-3.9, 1.01, 0.5], [3.6, 1.01, 0.5], [3.6, 1.01, 2.0]] {
        g.screw(p, 1);
    }
    // foregrip, grip, the folding stock
    g.block(POLYMER, [7.0, -0.6, -3.4], [8.5, 0.6, 0.6], 0.38);
    g.pistol_grip(-2.6, 0.0);
    for y in [-0.7, 0.7] {
        g.cable(PHOSPHATE, &[[-4.5, y, 2.0], [-12.0, y, 1.5]], 0.2);
        g.cable(PHOSPHATE, &[[-4.5, y, 0.4], [-12.0, y, -1.9]], 0.2);
    }
    g.block(PHOSPHATE, [-5.0, -0.9, 0.2], [-4.4, 0.9, 2.2], 0.1);
    g.block(GRIP, [-12.6, -1.0, -2.4], [-11.8, 1.0, 1.9], 0.25);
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

/// Arc Welder: an arc projector. A phosphated housing with a slotted vent
/// panel and a painted cover with a warning label, a steel shroud with
/// cooling rings, and deep inside it a ribbed ceramic insulator and two
/// copper electrodes; a gas tank slung under the shroud with its
/// regulator and dial, the power cable out of the back.
fn arc_welder() -> Weapon {
    let mut g = Gun::default();
    let axis = Xf::at([0.0, 0.0, 1.2]);
    g.block(PHOSPHATE, [-6.0, -1.0, -0.2], [3.5, 1.0, 2.6], 0.35);
    g.block(SLOTS, [-5.0, 0.97, 0.5], [-1.6, 1.04, 1.9], 0.03);
    g.block("paint_cream", [-1.3, 0.97, 0.4], [2.8, 1.06, 2.1], 0.06);
    g.block(HAZARD, [0.2, 1.05, 1.55], [1.8, 1.08, 1.95], 0.01);
    g.block("paint_cream", [-5.2, -1.06, 0.4], [2.8, -0.97, 2.1], 0.06);
    g.turned(PHOSPHATE, &bar(3.4, 4.2, 1.0, 0.1), 20, &axis);
    // the shroud and, deep inside, the insulator and electrodes
    g.turned(GUNMETAL, &[[4.1, 0.0], [4.1, 0.95], [10.7, 0.95], [11.1, 0.82], [11.1, 0.72], [9.4, 0.72], [9.4, 0.0]], 24, &axis);
    for k in 0..5 {
        let x = 5.0 + 0.75 * k as f32;
        g.turned(SOOT, &band(x, x + 0.25, 0.95, 0.14), 24, &axis);
    }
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
    // the gas tank under the shroud, its straps, regulator and dial
    let tank = Xf::at([0.0, 0.0, -0.55]);
    g.turned(GUNMETAL, &capsule(4.2, 10.4, 0.55), 20, &tank);
    for x in [5.2, 9.0] {
        g.turned(EDGE, &band(x, x + 0.3, 0.55, 0.05), 20, &tank);
        g.block(PHOSPHATE, [x, -0.15, -0.1], [x + 0.3, 0.15, 0.3], 0.03);
    }
    g.turned(BRASS, &rod(3.4, 4.3, 0.26), 12, &tank);
    let dial = Xf::axis(1).then(&Xf::at([3.8, 0.25, -0.55]));
    g.turned(EDGE, &bar(0.0, 0.25, 0.34, 0.05), 16, &dial);
    g.turned(CERAMIC, &[[0.26, 0.28], [0.26, 0.0]], 16, &dial);
    // the power cable and its strain relief
    g.turned(POLYMER, &[[-7.6, 0.0], [-7.6, 0.5], [-6.0, 0.7], [-6.0, 0.0]], 16, &Xf::at([0.0, 0.0, 0.8]));
    g.cable(CABLE, &[[-7.5, 0.0, 0.8], [-8.6, 0.0, 0.4], [-9.4, 0.3, -1.8], [-9.0, 0.8, -5.0], [-8.0, 1.2, -8.0]], 0.42);
    for p in [[-5.5, 1.01, 2.2], [3.0, 1.01, 2.2], [-5.5, 1.01, 0.1], [3.0, 1.01, 0.1]] {
        g.screw(p, 1);
    }
    g.pistol_grip(-2.8, -0.2);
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

/// Coil Lance: a long rifle with a coil accelerator. A phosphated chassis
/// with painted side covers and a rail, the coils sealed in a squared
/// shroud with slotted sides and a narrow charge window along its top, a
/// muzzle block, a precision stock with a cheek riser, a charge cell, and
/// a slim scope with turrets on rings.
fn coil_lance() -> Weapon {
    let mut g = Gun::default();
    let bore = Xf::at([0.0, 0.0, 1.1]);
    g.block(PHOSPHATE, [-7.0, -0.9, -0.3], [7.2, 0.9, 1.9], 0.15);
    for y in [0.86, -0.96] {
        g.block("paint_navy", [-6.0, y, 0.2], [6.0, y + 0.1, 1.5], 0.04);
    }
    g.rail(-6.5, 6.5, 1.9, 0.5);
    // the shroud: slotted sides, steel rails flanking the charge window
    g.block(PHOSPHATE, [7.0, -0.95, -0.3], [27.2, 0.95, 1.95], 0.3);
    for y in [0.92, -0.99] {
        g.block(SLOTS, [8.0, y, 0.2], [26.4, y + 0.07, 1.5], 0.02);
    }
    for y in [-0.3, 0.12] {
        g.block(EDGE, [8.0, y, 1.9], [26.4, y + 0.18, 2.1], 0.04);
    }
    let mut core = Mesh::default();
    core.cuboid([8.2, -0.05, 1.9], [26.2, 0.05, 1.93], TILE);
    g.put(CHARGE, core, &Xf::ID);
    g.block(PHOSPHATE, [27.2, -1.0, -0.4], [28.4, 1.0, 2.0], 0.2);
    g.turned(GUNMETAL, &[[28.3, 0.0], [28.3, 0.48], [28.6, 0.48], [28.6, 0.22], [27.9, 0.22], [27.9, 0.0]], 16, &bore);
    let mut front = Mesh::default();
    front.lathe(&[[27.95, 0.18], [27.95, 0.0]], 12, TILE);
    g.put(CHARGE, front, &bore);
    // the stock, cheek riser on two posts, pad; the grip and charge cell
    g.prism("paint_navy", &[[-7.0, 1.6], [-18.0, 1.4], [-18.5, 1.0], [-18.5, -2.6], [-17.5, -3.0], [-9.0, -1.0], [-7.0, -0.3]], 0.8);
    g.block(POLYMER, [-16.0, -0.6, 1.95], [-10.0, 0.6, 2.6], 0.22);
    for x in [-15.0, -11.4] {
        g.block(EDGE, [x, -0.12, 1.4], [x + 0.4, 0.12, 2.0], 0.04);
    }
    g.block(GRIP, [-19.1, -0.85, -3.0], [-18.45, 0.85, 1.6], 0.2);
    g.pistol_grip(-3.6, -0.3);
    g.block(POLYMER, [0.6, -0.6, -2.9], [3.2, 0.6, -0.25], 0.18);
    let mut window = Mesh::default();
    window.cuboid([-4.0, 0.95, 0.6], [-1.0, 0.98, 0.8], TILE);
    g.put(CHARGE, window, &Xf::ID);
    for p in [[-6.4, 0.97, 0.3], [6.6, 0.91, 0.3], [-6.4, 0.97, 1.5], [6.6, 0.91, 1.5]] {
        g.screw(p, 1);
    }
    // the scope: tube, bells, turrets, rings
    let scope = Xf::at([0.0, 0.0, 3.3]);
    g.turned(GUNMETAL, &[[-5.6, 0.0], [-5.6, 0.52], [-4.2, 0.52], [-3.5, 0.38], [2.2, 0.38], [3.3, 0.6], [4.8, 0.6], [4.8, 0.0]], 24, &scope);
    let mut eyepiece = Mesh::default();
    eyepiece.lathe(&[[-5.62, 0.0], [-5.62, 0.4]], 16, TILE);
    g.put(CHARGE, eyepiece, &scope);
    g.turned(EDGE, &bar(0.0, 0.45, 0.24, 0.04), 16, &Xf::axis(2).then(&Xf::at([-0.6, 0.0, 3.62])));
    g.turned(EDGE, &bar(0.0, 0.45, 0.24, 0.04), 16, &Xf::axis(1).then(&Xf::at([-0.6, 0.34, 3.3])));
    for x in [-2.8, 1.0] {
        g.turned(PHOSPHATE, &band(x, x + 0.55, 0.38, 0.08), 20, &scope);
        g.block(PHOSPHATE, [x, -0.4, 2.4], [x + 0.55, 0.4, 2.95], 0.05);
    }
    let muzzle = [28.6, 0.0, 1.1];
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
                rgb([0.12, 0.125, 0.14], k)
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
            name: PHOSPHATE,
            albedo: Rgba::from_fn(size, size, |u, v| {
                let k = 0.88 + 0.12 * fbm(u, v, 64, 2, 91) + 0.25 * scratches(u, v, 92);
                rgb([0.13, 0.135, 0.13], k)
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
