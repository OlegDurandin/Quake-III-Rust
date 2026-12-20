//! Ferrovane's weapons and pickups (GAME.md), made in code: the six
//! weapons with their muzzle flashes and the first-person mount, the slag
//! glob, the plating, coolant, ammunition and the Overclock cog, their
//! textures and shaders, and the scrap the drones break into.
//!
//! Weapon models have their grip at the origin, the barrel along +x and a
//! `tag_flash` at the muzzle.

use std::f32::consts::TAU;

use q3_content::image::Rgba;
use q3_content::noise;

use crate::md3::{Mesh, Model, Tag, static_model};

/// The shaders of the kit's surfaces (`models/fv/...`), in the shader
/// script [`shader_script`].
pub const STEEL: &str = "models/fv/steel";
pub const DARK: &str = "models/fv/dark_steel";
pub const COPPER: &str = "models/fv/copper";
pub const BRASS: &str = "models/fv/brass";

/// A glowing surface's shader: `models/fv/glow_<colour>`.
pub fn glow(colour: &str) -> String {
    format!("models/fv/glow_{colour}")
}

/// The glow colours and their RGB.
pub const GLOWS: [(&str, [f32; 3]); 5] = [
    ("cyan", [0.35, 0.9, 1.0]),
    ("amber", [1.0, 0.6, 0.15]),
    ("violet", [0.75, 0.6, 1.0]),
    ("molten", [1.0, 0.45, 0.08]),
    ("green", [0.45, 1.0, 0.5]),
];

fn model(name: &str, parts: Vec<(Mesh, String)>, tags: &[(&str, Tag)]) -> Model {
    let surfaces = parts
        .iter()
        .enumerate()
        .map(|(i, (m, shader))| m.surface(&format!("{name}_{i}"), shader))
        .collect();
    static_model(name, surfaces, tags)
}

/// One weapon: its model and where its muzzle is.
pub struct Weapon {
    pub name: &'static str,
    pub model: Model,
    pub muzzle: [f32; 3],
    /// The flash colour (a glow name).
    pub flash: &'static str,
}

/// The six weapons.
pub fn weapons() -> Vec<Weapon> {
    let mut out = Vec::new();

    // Rivet Punch: a pneumatic ram in a squat chamber
    {
        let mut body = Mesh::default();
        body.cylinder(0, -4.0, 8.0, [0.0, 0.0], 4.5, 12);
        body.cuboid([-6.0, -2.0, -8.0], [-1.0, 2.0, -2.0], 16.0); // grip
        let mut ram = Mesh::default();
        ram.cylinder(0, 8.0, 14.0, [0.0, 0.0], 2.0, 8);
        ram.cuboid([14.0, -4.0, -4.0], [18.0, 4.0, 4.0], 16.0);
        let mut hose = Mesh::default();
        hose.cylinder(0, -6.0, 6.0, [4.0, 5.0], 1.0, 6);
        let muzzle = [18.0, 0.0, 0.0];
        out.push(Weapon {
            name: "rivet_punch",
            model: model(
                "rivet_punch",
                vec![
                    (body, DARK.into()),
                    (ram, STEEL.into()),
                    (hose, BRASS.into()),
                ],
                &[("tag_flash", Tag::at(muzzle))],
            ),
            muzzle,
            flash: "amber",
        });
    }
    // Pulse Carbine: a slim receiver, a barrel with cyan coil rings
    {
        let mut body = Mesh::default();
        body.cuboid([-8.0, -1.5, -2.0], [10.0, 1.5, 2.5], 16.0);
        body.cuboid([-3.0, -1.2, -7.0], [0.0, 1.2, -2.0], 16.0); // grip
        body.cuboid([-16.0, -1.0, -3.0], [-8.0, 1.0, 1.0], 16.0); // stock
        let mut barrel = Mesh::default();
        barrel.cylinder(0, 10.0, 24.0, [0.0, 1.0], 1.0, 8);
        let mut rings = Mesh::default();
        for k in 0..4 {
            let x = 12.0 + 3.0 * k as f32;
            rings.cylinder(0, x, x + 1.2, [0.0, 1.0], 1.8, 10);
        }
        let muzzle = [24.0, 0.0, 1.0];
        out.push(Weapon {
            name: "pulse_carbine",
            model: model(
                "pulse_carbine",
                vec![
                    (body, STEEL.into()),
                    (barrel, DARK.into()),
                    (rings, glow("cyan")),
                ],
                &[("tag_flash", Tag::at(muzzle))],
            ),
            muzzle,
            flash: "cyan",
        });
    }
    // Scatter Coil: a wide flat body with three emitters side by side
    {
        let mut body = Mesh::default();
        body.cuboid([-6.0, -6.0, -2.0], [12.0, 6.0, 3.0], 16.0);
        body.cuboid([-3.0, -1.5, -8.0], [1.0, 1.5, -2.0], 16.0);
        let mut emitters = Mesh::default();
        let mut caps = Mesh::default();
        for y in [-4.0, 0.0, 4.0] {
            emitters.cylinder(0, 12.0, 20.0, [y, 0.5], 1.6, 8);
            caps.cylinder(0, 19.0, 20.5, [y, 0.5], 1.2, 8);
        }
        let muzzle = [20.5, 0.0, 0.5];
        out.push(Weapon {
            name: "scatter_coil",
            model: model(
                "scatter_coil",
                vec![
                    (body, DARK.into()),
                    (emitters, COPPER.into()),
                    (caps, glow("cyan")),
                ],
                &[("tag_flash", Tag::at(muzzle))],
            ),
            muzzle,
            flash: "cyan",
        });
    }
    // Slag Lobber: a crucible on a short tube, with cooling fins
    {
        let mut body = Mesh::default();
        body.cylinder(0, -4.0, 14.0, [0.0, 0.0], 3.0, 10);
        body.cuboid([-3.0, -1.5, -8.0], [1.0, 1.5, -2.0], 16.0);
        let mut crucible = Mesh::default();
        crucible.cylinder(2, 2.0, 9.0, [2.0, 0.0], 4.0, 12);
        let mut fins = Mesh::default();
        for k in 0..4 {
            let x = 4.0 + 2.5 * k as f32;
            fins.cuboid([x, -4.5, -1.0], [x + 0.8, 4.5, 1.0], 16.0);
        }
        let mut melt = Mesh::default();
        melt.cylinder(2, 8.8, 9.2, [2.0, 0.0], 3.4, 12);
        let muzzle = [14.0, 0.0, 0.0];
        out.push(Weapon {
            name: "slag_lobber",
            model: model(
                "slag_lobber",
                vec![
                    (body, DARK.into()),
                    (crucible, BRASS.into()),
                    (fins, STEEL.into()),
                    (melt, glow("molten")),
                ],
                &[("tag_flash", Tag::at(muzzle))],
            ),
            muzzle,
            flash: "molten",
        });
    }
    // Arc Welder: two electrodes with a gap, a gas tank underneath
    {
        let mut body = Mesh::default();
        body.cuboid([-6.0, -2.0, -1.0], [8.0, 2.0, 3.0], 16.0);
        body.cuboid([-3.0, -1.2, -7.0], [0.0, 1.2, -1.0], 16.0);
        let mut tank = Mesh::default();
        tank.cylinder(0, -4.0, 8.0, [0.0, -3.5], 2.2, 10);
        let mut prongs = Mesh::default();
        prongs.cylinder(0, 8.0, 18.0, [-1.6, 1.0], 0.7, 6);
        prongs.cylinder(0, 8.0, 18.0, [1.6, 1.0], 0.7, 6);
        let mut tips = Mesh::default();
        tips.sphere([18.0, -1.6, 1.0], 0.9, 4, 6);
        tips.sphere([18.0, 1.6, 1.0], 0.9, 4, 6);
        let muzzle = [19.0, 0.0, 1.0];
        out.push(Weapon {
            name: "arc_welder",
            model: model(
                "arc_welder",
                vec![
                    (body, STEEL.into()),
                    (tank, BRASS.into()),
                    (prongs, COPPER.into()),
                    (tips, glow("violet")),
                ],
                &[("tag_flash", Tag::at(muzzle))],
            ),
            muzzle,
            flash: "violet",
        });
    }
    // Coil Lance: a long rail wrapped in copper coils
    {
        let mut body = Mesh::default();
        body.cuboid([-10.0, -1.5, -2.5], [6.0, 1.5, 2.0], 16.0);
        body.cuboid([-3.0, -1.2, -8.0], [0.0, 1.2, -2.5], 16.0);
        let mut rails = Mesh::default();
        rails.cuboid([6.0, -1.8, 1.5], [32.0, -0.8, 2.5], 16.0);
        rails.cuboid([6.0, 0.8, 1.5], [32.0, 1.8, 2.5], 16.0);
        let mut coils = Mesh::default();
        for k in 0..6 {
            let x = 8.0 + 4.0 * k as f32;
            coils.cylinder(0, x, x + 2.0, [0.0, 2.0], 2.6, 10);
        }
        let mut core = Mesh::default();
        core.cylinder(0, 6.0, 31.0, [0.0, 2.0], 0.5, 6);
        let muzzle = [32.0, 0.0, 2.0];
        out.push(Weapon {
            name: "coil_lance",
            model: model(
                "coil_lance",
                vec![
                    (body, DARK.into()),
                    (rails, STEEL.into()),
                    (coils, COPPER.into()),
                    (core, glow("amber")),
                ],
                &[("tag_flash", Tag::at(muzzle))],
            ),
            muzzle,
            flash: "amber",
        });
    }
    out
}

/// A weapon's muzzle flash: two crossed quads at the origin (the engine
/// places it at `tag_flash`).
pub fn flash(name: &str, colour: &str) -> Model {
    let mut m = Mesh::default();
    let (l, w) = (10.0, 5.0);
    m.quad(
        [[0.0, -w, 0.0], [l, -w, 0.0], [l, w, 0.0], [0.0, w, 0.0]],
        [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
    );
    m.quad(
        [[0.0, w, 0.0], [l, w, 0.0], [l, -w, 0.0], [0.0, -w, 0.0]],
        [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
    );
    m.quad(
        [[0.0, 0.0, -w], [l, 0.0, -w], [l, 0.0, w], [0.0, 0.0, w]],
        [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
    );
    m.quad(
        [[0.0, 0.0, w], [l, 0.0, w], [l, 0.0, -w], [0.0, 0.0, -w]],
        [[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
    );
    static_model(
        &format!("{name}_flash"),
        vec![m.surface("flash", &format!("models/fv/flash_{colour}"))],
        &[],
    )
}

/// The first-person mount: no surfaces, a `tag_weapon` that puts the
/// weapon low on the right of the view.
pub fn hand() -> Model {
    static_model(
        "hand",
        vec![],
        &[("tag_weapon", Tag::at([4.0, -6.0, -6.0]))],
    )
}

/// The Slag Lobber's glob.
pub fn slag_glob() -> Model {
    let mut m = Mesh::default();
    m.sphere([0.0; 3], 3.5, 6, 10);
    static_model("slag_glob", vec![m.surface("glob", &glow("molten"))], &[])
}

/// The Arc Welder's hit spark: a small burst of spikes.
pub fn arc_spark() -> Model {
    let mut m = Mesh::default();
    for k in 0..6 {
        let mut s = Mesh::default();
        s.cuboid([0.0, -0.4, -0.4], [6.0, 0.4, 0.4], 8.0);
        s.rotate((k as f32 * 1.3).sin() * 0.9, k as f32 * TAU / 6.0);
        m.append(&s);
    }
    static_model("arc_spark", vec![m.surface("spark", &glow("violet"))], &[])
}

/// A pickup item: its file name and model.
pub fn items() -> Vec<(&'static str, Model)> {
    let mut out = Vec::new();
    // plating: curved plates of steel; the heavy one doubled and amber-edged
    let plate = |w: f32, h: f32, z0: f32| {
        let mut m = Mesh::default();
        let n = 6;
        for i in 0..n {
            let a0 = -0.6 + 1.2 * i as f32 / n as f32;
            let a1 = -0.6 + 1.2 * (i + 1) as f32 / n as f32;
            let (x0, y0) = (w * a0.sin(), -w * (1.0 - a0.cos()) * 0.6);
            let (x1, y1) = (w * a1.sin(), -w * (1.0 - a1.cos()) * 0.6);
            let p = |x: f32, y: f32, z: f32| [y, x, z];
            m.quad(
                [
                    p(x0, y0, z0),
                    p(x1, y1, z0),
                    p(x1, y1, z0 + h),
                    p(x0, y0, z0 + h),
                ],
                [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
            );
            m.quad(
                [
                    p(x1, y1 - 1.0, z0),
                    p(x0, y0 - 1.0, z0),
                    p(x0, y0 - 1.0, z0 + h),
                    p(x1, y1 - 1.0, z0 + h),
                ],
                [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]],
            );
        }
        m
    };
    out.push((
        "plating_scrap",
        model(
            "plating_scrap",
            vec![(plate(6.0, 8.0, 0.0), STEEL.into())],
            &[],
        ),
    ));
    out.push((
        "plating",
        model("plating", vec![(plate(12.0, 18.0, 0.0), STEEL.into())], &[]),
    ));
    {
        let mut edge = Mesh::default();
        edge.cuboid([-1.5, -12.0, 18.0], [1.5, 12.0, 20.0], 16.0);
        edge.cuboid([-1.5, -12.0, -2.0], [1.5, 12.0, 0.0], 16.0);
        let mut both = plate(12.0, 18.0, 0.0);
        let mut second = plate(12.0, 18.0, 0.0);
        second.translate([-2.5, 0.0, 0.0]);
        both.append(&second);
        out.push((
            "plating_heavy",
            model(
                "plating_heavy",
                vec![(both, STEEL.into()), (edge, glow("amber"))],
                &[],
            ),
        ));
    }
    // coolant: canisters with a glowing band
    let canister = |r: f32, h: f32| {
        let mut shell = Mesh::default();
        shell.cylinder(2, 0.0, h, [0.0, 0.0], r, 12);
        shell.cylinder(2, h, h + 2.0, [0.0, 0.0], r * 0.4, 8);
        let mut band = Mesh::default();
        band.cylinder(2, h * 0.4, h * 0.6, [0.0, 0.0], r + 0.3, 12);
        (shell, band)
    };
    for (name, r, h) in [
        ("coolant_cell", 3.0, 8.0),
        ("coolant", 5.0, 14.0),
        ("coolant_reserve", 8.0, 22.0),
    ] {
        let (shell, band) = canister(r, h);
        out.push((
            name,
            model(name, vec![(shell, STEEL.into()), (band, glow("cyan"))], &[]),
        ));
    }
    // ammunition: a small box with the weapon's colour
    for (name, colour) in [
        ("ammo_pulse", "cyan"),
        ("ammo_scatter", "green"),
        ("ammo_slag", "molten"),
        ("ammo_arc", "violet"),
        ("ammo_lance", "amber"),
    ] {
        let mut boxm = Mesh::default();
        boxm.cuboid([-5.0, -6.0, 0.0], [5.0, 6.0, 8.0], 16.0);
        let mut stripe = Mesh::default();
        stripe.cuboid([-5.3, -6.3, 5.0], [5.3, 6.3, 6.5], 16.0);
        out.push((
            name,
            model(name, vec![(boxm, DARK.into()), (stripe, glow(colour))], &[]),
        ));
    }
    // Overclock: a cog with eight teeth around a glowing hub
    {
        let mut cog = Mesh::default();
        cog.cylinder(0, -1.5, 1.5, [0.0, 10.0], 7.0, 16);
        for k in 0..8 {
            let a = k as f32 * TAU / 8.0;
            let mut tooth = Mesh::default();
            tooth.cuboid([-1.5, -1.5, 6.0], [1.5, 1.5, 10.0], 8.0);
            // turn the tooth about x by a: (y, z) rotate
            for v in &mut tooth.verts {
                let (y, z) = (v.pos[1], v.pos[2]);
                v.pos[1] = y * a.cos() - z * a.sin();
                v.pos[2] = y * a.sin() + z * a.cos();
                let (ny, nz) = (v.normal[1], v.normal[2]);
                v.normal[1] = ny * a.cos() - nz * a.sin();
                v.normal[2] = ny * a.sin() + nz * a.cos();
            }
            tooth.translate([0.0, 0.0, 10.0]);
            cog.append(&tooth);
        }
        let mut hub = Mesh::default();
        hub.cylinder(0, -2.0, 2.0, [0.0, 10.0], 3.0, 12);
        out.push((
            "overclock",
            model(
                "overclock",
                vec![(cog, BRASS.into()), (hub, glow("amber"))],
                &[],
            ),
        ));
    }
    out
}

/// The scrap a drone breaks into (the engine's gib models): bent plates,
/// a gear, a piston, a lens, a coil.
pub fn scrap() -> Vec<(&'static str, Model)> {
    let names = [
        "abdomen",
        "arm",
        "brain",
        "chest",
        "fist",
        "foot",
        "forearm",
        "intestine",
        "leg",
        "skull",
    ];
    names
        .iter()
        .enumerate()
        .map(|(i, &name)| {
            let mut m = Mesh::default();
            let s = 2.0 + (i % 3) as f32;
            match i % 4 {
                0 => m.cuboid([-s, -s * 0.8, -0.6], [s, s * 0.8, 0.6], 8.0),
                1 => m.cylinder(0, -s, s, [0.0, 0.0], s * 0.45, 8),
                2 => m.sphere([0.0; 3], s * 0.7, 4, 8),
                _ => {
                    m.cuboid([-s, -0.8, -0.8], [s, 0.8, 0.8], 8.0);
                    m.cuboid([-0.8, -s, -0.8], [0.8, s, 0.8], 8.0);
                }
            }
            m.rotate(i as f32 * 0.7, i as f32 * 1.1);
            let shader = if name == "brain" {
                glow("cyan")
            } else if i % 2 == 0 {
                DARK.to_owned()
            } else {
                STEEL.to_owned()
            };
            (
                name,
                static_model(name, vec![m.surface(name, &shader)], &[]),
            )
        })
        .collect()
}

// ---- textures and shaders ---------------------------------------------

/// A metal texture of base colour `c`: brushed grain and wear.
pub fn metal_texture(c: [f32; 3], seed: u32) -> Rgba {
    Rgba::from_fn(128, 128, |u, v| {
        let grain = noise::fbm(u * 0.2, v * 6.0, 8, 3, seed) * 0.2;
        let wear = noise::fbm(u, v, 4, 3, seed + 1);
        let k = 0.8 + grain + 0.2 * (wear - 0.5);
        [c[0] * k, c[1] * k, c[2] * k, 1.0]
    })
}

/// A soft round glow for flashes and sprites: white to transparent black
/// (they are added).
pub fn glow_sprite(c: [f32; 3], size: usize, hardness: f32) -> Rgba {
    Rgba::from_fn(size, size, |u, v| {
        let (x, y) = (u * 2.0 - 1.0, v * 2.0 - 1.0);
        let r = (x * x + y * y).sqrt();
        let a = (1.0 - r).clamp(0.0, 1.0).powf(hardness);
        [c[0] * a, c[1] * a, c[2] * a, 1.0]
    })
}

/// A muzzle flash texture: a hot core flaring along the quad (u along).
pub fn flash_texture(c: [f32; 3]) -> Rgba {
    Rgba::from_fn(64, 32, |u, v| {
        let y = (v * 2.0 - 1.0).abs();
        let along = (1.0 - u).powf(0.7) * (u * 6.0).min(1.0);
        let width = 0.25 + 0.75 * (1.0 - u);
        let a = (1.0 - y / width).clamp(0.0, 1.0).powi(2) * along;
        let hot = a * a;
        [
            c[0] * a + hot * 0.5,
            c[1] * a + hot * 0.5,
            c[2] * a + hot * 0.5,
            1.0,
        ]
    })
}

/// The kit's shader script.
pub fn shader_script() -> String {
    let mut out = String::from("// Ferrovane: weapons, pickups and scrap\n\n");
    for (name, tex) in [
        (STEEL, "steel"),
        (DARK, "dark_steel"),
        (COPPER, "copper"),
        (BRASS, "brass"),
    ] {
        out.push_str(&format!("{name}\n{{\n\t{{\n\t\tmap models/fv/{tex}.tga\n\t\trgbGen lightingDiffuse\n\t}}\n}}\n\n"));
    }
    for (colour, c) in GLOWS {
        out.push_str(&format!(
            "{}\n{{\n\t{{\n\t\tmap $whiteimage\n\t\trgbGen wave sin 0.85 0.15 0 0.7\n\t}}\n\t{{\n\t\tmap $whiteimage\n\t\tblendfunc GL_DST_COLOR GL_ZERO\n\t\trgbGen const ( {:.2} {:.2} {:.2} )\n\t}}\n}}\n\n",
            glow(colour),
            c[0],
            c[1],
            c[2]
        ));
        out.push_str(&format!(
            "models/fv/flash_{colour}\n{{\n\tsort additive\n\tcull none\n\t{{\n\t\tmap models/fv/flash_{colour}.tga\n\t\tblendfunc GL_ONE GL_ONE\n\t}}\n}}\n\n"
        ));
    }
    out
}

/// The base colours of the kit's metals.
pub const METALS: [(&str, [f32; 3]); 4] = [
    ("steel", [0.62, 0.64, 0.66]),
    ("dark_steel", [0.22, 0.23, 0.25]),
    ("copper", [0.72, 0.42, 0.25]),
    ("brass", [0.70, 0.58, 0.30]),
];

/// An item's icon for the HUD: its shape in its colour on a dark tile.
pub fn icon(name: &str) -> Rgba {
    let colour = |n: &str| {
        GLOWS
            .iter()
            .find(|(c, _)| *c == n)
            .map_or([0.8; 3], |(_, c)| *c)
    };
    let (shape, c): (u8, [f32; 3]) = match name {
        "plating_scrap" => (b's', [0.7, 0.72, 0.75]),
        "plating" => (b'p', [0.75, 0.78, 0.8]),
        "plating_heavy" => (b'P', colour("amber")),
        "coolant_cell" => (b'c', colour("cyan")),
        "coolant" => (b'C', colour("cyan")),
        "coolant_reserve" => (b'R', colour("cyan")),
        "overclock" => (b'o', colour("amber")),
        "rivet_punch" => (b'1', colour("amber")),
        "pulse_carbine" | "ammo_pulse" => (b'2', colour("cyan")),
        "scatter_coil" | "ammo_scatter" => (b'3', colour("green")),
        "slag_lobber" | "ammo_slag" => (b'4', colour("molten")),
        "arc_welder" | "ammo_arc" => (b'5', colour("violet")),
        "coil_lance" | "ammo_lance" => (b'6', colour("amber")),
        _ => (b'?', [0.8; 3]),
    };
    Rgba::from_fn(64, 64, |u, v| {
        let (x, y) = (u * 2.0 - 1.0, v * 2.0 - 1.0);
        let r = (x * x + y * y).sqrt();
        let on = match shape {
            b's' | b'p' | b'P' => {
                // a shield: a rounded top, a pointed bottom
                let w = if y < 0.2 {
                    0.7
                } else {
                    0.7 * (1.0 - (y - 0.2) / 0.7)
                };
                let edge = if shape == b'P' { 0.12 } else { 0.0 };
                let size = if shape == b's' { 0.6 } else { 1.0 };
                x.abs() < w * size
                    && y > -0.75 * size
                    && y < 0.9 * size
                    && !(edge > 0.0
                        && x.abs() < w - edge
                        && y > -0.75 + edge
                        && y < 0.9 - edge * 2.0)
                    || (edge > 0.0 && x.abs() < 0.2 && y.abs() < 0.3)
            }
            b'c' | b'C' | b'R' => {
                let w = match shape {
                    b'c' => 0.3,
                    b'C' => 0.45,
                    _ => 0.6,
                };
                (x.abs() < w && y.abs() < 0.75)
                    && !(x.abs() < w - 0.12 && (y.abs() > 0.15 && y.abs() < 0.6))
            }
            b'o' => {
                let a = y.atan2(x);
                // eight teeth: the rim steps out where sin(8a) is positive
                let teeth = if (a * 8.0).sin() > 0.0 { 0.8 } else { 0.62 };
                r < teeth && r > 0.25
            }
            b'1'..=b'6' => {
                // a weapon: a bar with a grip, and the slot's number of dots
                let n = (shape - b'0') as i32;
                let bar = y.abs() < 0.12 && x.abs() < 0.8;
                let grip = (x + 0.35).abs() < 0.1 && (0.0..0.5).contains(&y);
                let dots = (0..n).any(|i| {
                    let cx = -0.75 + 0.3 * i as f32;
                    ((x - cx).powi(2) + (y + 0.55).powi(2)).sqrt() < 0.1
                });
                bar || grip || dots
            }
            _ => r < 0.5,
        };
        let tile = if x.abs() > 0.92 || y.abs() > 0.92 {
            0.25
        } else {
            0.08
        };
        if on {
            [c[0], c[1], c[2], 1.0]
        } else {
            [tile, tile, tile * 1.1, if r > 1.35 { 0.0 } else { 0.85 }]
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_weapon_has_a_muzzle_tag_and_fits() {
        let w = weapons();
        assert_eq!(w.len(), 6);
        for weapon in &w {
            assert_eq!(weapon.model.tag_names, ["tag_flash"]);
            let b = weapon.model.to_md3();
            assert_eq!(&b[0..4], b"IDP3");
        }
    }

    #[test]
    fn every_item_of_the_list_has_a_model() {
        let names: Vec<&str> = items().iter().map(|(n, _)| *n).collect();
        for n in [
            "plating_scrap",
            "plating",
            "plating_heavy",
            "coolant_cell",
            "coolant",
            "coolant_reserve",
            "overclock",
            "ammo_pulse",
            "ammo_lance",
        ] {
            assert!(names.contains(&n), "{n}");
        }
    }
}
