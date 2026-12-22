//! Ferrovane's first arena, the Pour Hall (GAME.md, step 7): a casting
//! hall of the Vane, made in code and compiled with the Rust q3map (BSP,
//! vis, light). Designed here; nothing in it comes from another game.
//!
//! The plan, x east, y north, z up (units; a drone stands 56 high, steps
//! up 18, jumps about 45):
//!
//! - the casting floor in the middle (x 640..1664, z 0), crossed east to
//!   west by a channel of molten slag (y 704..832, x 896..1408): it glows,
//!   it burns, and one steel bridge spans it (x 1088..1216); a running
//!   drone can jump it anywhere;
//! - a raised wing at each end (top z 128), lit cold through a skylight
//!   shaft, with two stairs down to the casting floor;
//! - a gantry along the north and south walls (z 256) over the casting
//!   floor, reached by stairs at the wings' corners and by two jump pads
//!   from the floor;
//! - four steel pillars at the gantries' inner corners for cover, and
//!   roof beams with work lamps hung under them (spotlights down onto the
//!   gantries and the casting floor).
//!
//! The strong pickups sit where taking them costs something: the Coil
//! Lance out on the north gantry, the Heavy Plating on the bridge over the
//! slag, the Reserve Tank and the Overclock at the gantries' ends.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use q3_content::image::{Rgba, normal_map};
use q3_content::materials::{self, Material};
use q3_content::noise::{fbm, value};

/// The map's name (`maps/fv_pour_hall.bsp`); the menu shows it as
/// "Pour Hall".
pub const MAP: &str = "fv_pour_hall";

/// The hall's inside: x, y, and the ceiling's height.
pub const SIZE: [f32; 3] = [2304.0, 1536.0, 448.0];

/// The top of the wings.
pub const WING: f32 = 128.0;

/// The gantries' walking height.
pub const GANTRY: f32 = 256.0;

/// The west wing's east edge (the east wing's west edge is
/// `SIZE[0] - WEST_EDGE`).
const WEST_EDGE: f32 = 640.0;

/// The slag channel: x and y ranges, its bed and the slag's surface.
const CHANNEL: ([f32; 2], [f32; 2]) = ([896.0, 1408.0], [704.0, 832.0]);
const CHANNEL_BED: f32 = -64.0;
const SLAG_TOP: f32 = -32.0;

/// The bridge over the slag, x range.
const BRIDGE: [f32; 2] = [1088.0, 1216.0];

/// The gantries' depth from the north and south walls.
const GANTRY_DEPTH: f32 = 192.0;

/// The skylights over the wings: x ranges (west, east) and the y range.
const SKYLIGHTS: ([[f32; 2]; 2], [f32; 2]) = ([[192.0, 448.0], [1856.0, 2112.0]], [640.0, 896.0]);

/// The camera points of the before/after screenshots: x y z yaw (as
/// `setviewpos`).
pub const VIEWS: [[f32; 4]; 6] = [
    [700.0, 768.0, 40.0, 0.0],
    [1152.0, 400.0, 40.0, 90.0],
    [320.0, 1200.0, 168.0, 315.0],
    [1152.0, 1440.0, 296.0, 270.0],
    [2000.0, 400.0, 168.0, 160.0],
    [1500.0, 120.0, 296.0, 180.0],
];

// the world's textures (`textures/fv/<name>`)
const CONCRETE: &str = "fv/concrete";
const STEEL: &str = "fv/scorched_steel";
const PANEL: &str = "fv/metal_panel";
const PAINTED: &str = "fv/painted_metal";
const SLAG: &str = "fv/slag";
const SKY: &str = "fv/sky";
const TRIGGER: &str = "fv/trigger";
const LAMP: &str = "fv/lamp";

/// The roof beams' x (along y, wall to wall).
const BEAMS: [f32; 5] = [640.0, 896.0, 1152.0, 1408.0, 1664.0];

/// The work lamps hung under the beams, x y: three over each gantry and
/// four over the casting floor, beside the channel.
const LAMPS: [[f32; 2]; 10] = [
    [640.0, 96.0],
    [1152.0, 96.0],
    [1664.0, 96.0],
    [640.0, SIZE[1] - 96.0],
    [1152.0, SIZE[1] - 96.0],
    [1664.0, SIZE[1] - 96.0],
    [896.0, 480.0],
    [1408.0, 480.0],
    [896.0, SIZE[1] - 480.0],
    [1408.0, SIZE[1] - 480.0],
];

/// An axis-aligned brush with one shader on every face.
struct Brush {
    lo: [f32; 3],
    hi: [f32; 3],
    shader: &'static str,
}

fn point(p: [f32; 3]) -> String {
    format!("( {} {} {} )", p[0], p[1], p[2])
}

impl Brush {
    /// The `.map` text: for each face three points ordered so that
    /// q3map's `PlaneFromPoints` gives the outward normal; textures at a
    /// scale of 0.5 (a 512 texture over 256 units).
    fn write(&self, out: &mut String) {
        let (l, h) = (self.lo, self.hi);
        let faces: [[[f32; 3]; 3]; 6] = [
            [[h[0], l[1], l[2]], [h[0], l[1], h[2]], [h[0], h[1], l[2]]],
            [[l[0], l[1], l[2]], [l[0], h[1], l[2]], [l[0], l[1], h[2]]],
            [[l[0], h[1], l[2]], [h[0], h[1], l[2]], [l[0], h[1], h[2]]],
            [[l[0], l[1], l[2]], [l[0], l[1], h[2]], [h[0], l[1], l[2]]],
            [[l[0], l[1], h[2]], [l[0], h[1], h[2]], [h[0], l[1], h[2]]],
            [[l[0], l[1], l[2]], [h[0], l[1], l[2]], [l[0], h[1], l[2]]],
        ];
        out.push_str("{\n");
        for [a, b, c] in faces {
            let _ = writeln!(
                out,
                "{} {} {} {} 0 0 0 0.5 0.5 0 0 0",
                point(a),
                point(b),
                point(c),
                self.shader
            );
        }
        out.push_str("}\n");
    }
}

fn b(lo: [f32; 3], hi: [f32; 3], shader: &'static str) -> Brush {
    Brush { lo, hi, shader }
}

/// `x` mirrored to the east half.
fn east(x: f32) -> f32 {
    SIZE[0] - x
}

/// A flight of stairs of `n` steps 16 high from `z0`, along x from `x0`
/// (steps `depth` deep, rising towards +x if `up_east`, else towards -x),
/// over the y range `y`.
#[allow(clippy::too_many_arguments)]
fn stairs(
    v: &mut Vec<Brush>,
    x0: f32,
    up_east: bool,
    depth: f32,
    y: [f32; 2],
    z0: f32,
    n: usize,
    shader: &'static str,
) {
    for i in 0..n {
        let top = z0 + 16.0 * (i + 1) as f32;
        let (a, c) = if up_east {
            (x0 + depth * i as f32, x0 + depth * (i + 1) as f32)
        } else {
            (x0 - depth * (i + 1) as f32, x0 - depth * i as f32)
        };
        v.push(b([a, y[0], z0], [c, y[1], top], shader));
    }
}

fn brushes() -> Vec<Brush> {
    let [w, d, h] = SIZE;
    let t = 16.0;
    let base = -96.0;
    let ([cx0, cx1], [cy0, cy1]) = CHANNEL;
    let mut v = vec![
        // the hull
        b([-t, -t, base - t], [w + t, d + t, base], CONCRETE),
        b([-t, -t, base], [0.0, d + t, h + t], CONCRETE),
        b([w, -t, base], [w + t, d + t, h + t], CONCRETE),
        b([0.0, -t, base], [w, 0.0, h + t], CONCRETE),
        b([0.0, d, base], [w, d + t, h + t], CONCRETE),
        // the casting floor around the channel
        b(
            [WEST_EDGE, 0.0, base],
            [east(WEST_EDGE), cy0, 0.0],
            CONCRETE,
        ),
        b([WEST_EDGE, cy1, base], [east(WEST_EDGE), d, 0.0], CONCRETE),
        b([WEST_EDGE, cy0, base], [cx0, cy1, 0.0], CONCRETE),
        b([cx1, cy0, base], [east(WEST_EDGE), cy1, 0.0], CONCRETE),
        // the channel's bed, the slag, the bridge
        b([cx0, cy0, base], [cx1, cy1, CHANNEL_BED], STEEL),
        b([cx0, cy0, CHANNEL_BED], [cx1, cy1, SLAG_TOP], SLAG),
        b(
            [BRIDGE[0], cy0 - 16.0, -16.0],
            [BRIDGE[1], cy1 + 16.0, 0.0],
            PANEL,
        ),
        // the wings
        b([0.0, 0.0, base], [WEST_EDGE, d, WING], CONCRETE),
        b([east(WEST_EDGE), 0.0, base], [w, d, WING], CONCRETE),
        // the wings' steel edges
        b(
            [WEST_EDGE - 8.0, 0.0, WING - 24.0],
            [WEST_EDGE, d, WING],
            STEEL,
        ),
        b(
            [east(WEST_EDGE), 0.0, WING - 24.0],
            [east(WEST_EDGE) + 8.0, d, WING],
            STEEL,
        ),
    ];
    // the stairs from the wings down to the casting floor: 7 steps, the
    // floor the 8th
    for y in [[256.0, 448.0], [1088.0, 1280.0]] {
        stairs(&mut v, WEST_EDGE + 224.0, false, 32.0, y, 0.0, 7, STEEL);
        stairs(
            &mut v,
            east(WEST_EDGE + 224.0),
            true,
            32.0,
            y,
            0.0,
            7,
            STEEL,
        );
    }
    // the gantries and their low railings, with a gap for the jump pads'
    // landing
    for (y0, y1, rail) in [
        (0.0, GANTRY_DEPTH, GANTRY_DEPTH - 8.0),
        (d - GANTRY_DEPTH, d, d - GANTRY_DEPTH),
    ] {
        v.push(b(
            [WEST_EDGE, y0, GANTRY - 16.0],
            [east(WEST_EDGE), y1, GANTRY],
            PANEL,
        ));
        for (a, c) in [(WEST_EDGE, 1088.0), (1216.0, east(WEST_EDGE))] {
            v.push(b([a, rail, GANTRY], [c, rail + 8.0, GANTRY + 24.0], STEEL));
        }
    }
    // the stairs from the wings up to the gantries: 8 steps of 32 at the
    // wings' four corners, rising towards the hall
    for (y0, y1) in [(0.0, GANTRY_DEPTH), (d - GANTRY_DEPTH, d)] {
        stairs(
            &mut v,
            WEST_EDGE - 256.0,
            true,
            32.0,
            [y0, y1],
            WING,
            8,
            STEEL,
        );
        stairs(
            &mut v,
            east(WEST_EDGE - 256.0),
            false,
            32.0,
            [y0, y1],
            WING,
            8,
            STEEL,
        );
    }
    // pillars at the gantries' inner corners
    for x in [cx0, cx1] {
        for y in [GANTRY_DEPTH + 32.0, d - GANTRY_DEPTH - 32.0] {
            v.push(b([x - 32.0, y - 32.0, 0.0], [x + 32.0, y + 32.0, h], STEEL));
        }
    }
    // the jump pads' plates
    for y in [352.0, d - 352.0] {
        v.push(b([1112.0, y - 40.0, 0.0], [1192.0, y + 40.0, 4.0], PAINTED));
    }
    // the ceiling around the skylights, and their shafts and sky
    let ([wx, ex], [sy0, sy1]) = SKYLIGHTS;
    v.push(b([0.0, 0.0, h], [w, sy0, h + t], CONCRETE));
    v.push(b([0.0, sy1, h], [w, d, h + t], CONCRETE));
    let mut x = 0.0;
    for [a, c] in [wx, ex] {
        v.push(b([x, sy0, h], [a, sy1, h + t], CONCRETE));
        x = c;
        let top = h + 128.0;
        v.push(b([a - t, sy0 - t, h + t], [c + t, sy0, top], CONCRETE));
        v.push(b([a - t, sy1, h + t], [c + t, sy1 + t, top], CONCRETE));
        v.push(b([a - t, sy0, h + t], [a, sy1, top], CONCRETE));
        v.push(b([c, sy0, h + t], [c + t, sy1, top], CONCRETE));
        v.push(b([a - t, sy0 - t, top], [c + t, sy1 + t, top + t], SKY));
    }
    v.push(b([x, sy0, h], [w, sy1, h + t], CONCRETE));
    // the roof beams, and the work lamps hung under them
    for x in BEAMS {
        v.push(b([x - 16.0, 0.0, h - 40.0], [x + 16.0, d, h], STEEL));
    }
    for [x, y] in LAMPS {
        v.push(b(
            [x - 24.0, y - 24.0, h - 52.0],
            [x + 24.0, y + 24.0, h - 40.0],
            PANEL,
        ));
        v.push(b(
            [x - 20.0, y - 20.0, h - 56.0],
            [x + 20.0, y + 20.0, h - 52.0],
            LAMP,
        ));
    }
    // small lamps under the gantries
    for x in [768.0, 1152.0, 1536.0] {
        for y in [96.0, d - 96.0] {
            v.push(b([x - 16.0, y - 16.0, GANTRY - 24.0], [x + 16.0, y + 16.0, GANTRY - 16.0], PANEL));
            v.push(b([x - 12.0, y - 12.0, GANTRY - 28.0], [x + 12.0, y + 12.0, GANTRY - 24.0], LAMP));
        }
    }
    v
}

/// An entity's keys.
fn entity(out: &mut String, keys: &[(&str, String)]) {
    out.push_str("{\n");
    for (k, v) in keys {
        let _ = writeln!(out, "\"{k}\" \"{v}\"");
    }
    out.push_str("}\n");
}

fn at(classname: &str, o: [f32; 3]) -> Vec<(&'static str, String)> {
    vec![
        ("classname", classname.to_owned()),
        ("origin", format!("{} {} {}", o[0], o[1], o[2])),
    ]
}

/// The pickups: (classname, position on the floor it stands on).
pub fn items() -> Vec<(&'static str, [f32; 3])> {
    let d = SIZE[1];
    let g = GANTRY;
    vec![
        // weapons
        ("weapon_coil_lance", [1152.0, d - 96.0, g + 24.0]),
        ("weapon_arc_welder", [1152.0, 96.0, g + 24.0]),
        ("weapon_slag_lobber", [160.0, 768.0, WING + 24.0]),
        ("weapon_scatter_coil", [east(160.0), 768.0, WING + 24.0]),
        ("weapon_scatter_coil", [960.0, 1240.0, 24.0]),
        ("weapon_pulse_carbine", [east(960.0), 296.0, 24.0]),
        // ammo by the weapons
        ("ammo_lance", [1040.0, d - 96.0, g + 24.0]),
        ("ammo_arc", [1264.0, 96.0, g + 24.0]),
        ("ammo_slag", [160.0, 640.0, WING + 24.0]),
        ("ammo_scatter", [east(160.0), 896.0, WING + 24.0]),
        ("ammo_pulse", [east(960.0), 400.0, 24.0]),
        // plating and coolant
        ("item_plating_heavy", [1152.0, 768.0, 24.0]),
        ("item_plating", [400.0, 1400.0, WING + 24.0]),
        ("item_plating", [east(400.0), 136.0, WING + 24.0]),
        (
            "item_coolant_reserve",
            [WEST_EDGE + 64.0, d - 96.0, g + 24.0],
        ),
        ("item_overclock", [east(WEST_EDGE + 64.0), 96.0, g + 24.0]),
        ("item_coolant", [96.0, 96.0, WING + 24.0]),
        ("item_coolant", [east(96.0), d - 96.0, WING + 24.0]),
        ("item_coolant", [1152.0, 560.0, 24.0]),
        ("item_coolant", [1152.0, 976.0, 24.0]),
    ]
    .into_iter()
    .chain((0..4).map(|i| {
        (
            "item_plating_scrap",
            [992.0 + 96.0 * i as f32, 1056.0, 24.0],
        )
    }))
    .chain((0..4).map(|i| ("item_coolant_cell", [992.0 + 96.0 * i as f32, 480.0, 24.0])))
    .collect()
}

/// The drones' starts: x y z yaw.
pub fn spawns() -> Vec<[f32; 4]> {
    let d = SIZE[1];
    vec![
        [96.0, 384.0, WING + 24.0, 0.0],
        [96.0, 1152.0, WING + 24.0, 0.0],
        [east(96.0), 384.0, WING + 24.0, 180.0],
        [east(96.0), 1152.0, WING + 24.0, 180.0],
        [760.0, 560.0, 24.0, 45.0],
        [east(760.0), 976.0, 24.0, 225.0],
        [900.0, d - 96.0, GANTRY + 24.0, 0.0],
        [east(900.0), 96.0, GANTRY + 24.0, 180.0],
    ]
}

/// The `.map` file.
pub fn map_text() -> String {
    let mut out = String::from(
        "// Ferrovane, the Pour Hall: generated by fv-content (crates/fv-content/src/arena.rs)\n{\n\"classname\" \"worldspawn\"\n\"message\" \"Pour Hall\"\n\"_ambient\" \"6\"\n\"_gridscale\" \"0.45\"\n\"music\" \"music/fv_arena.wav\"\n",
    );
    for br in brushes() {
        br.write(&mut out);
    }
    out.push_str("}\n");
    let s = |v: &str| v.to_owned();
    for [x, y, z, yaw] in spawns() {
        let mut k = at("info_player_deathmatch", [x, y, z]);
        k.push(("angle", format!("{yaw}")));
        entity(&mut out, &k);
    }
    for (class, o) in items() {
        entity(&mut out, &at(class, o));
    }
    // the jump pads: from the casting floor up to the gantries
    for (i, (y, land)) in [(352.0, 96.0), (SIZE[1] - 352.0, SIZE[1] - 96.0)]
        .into_iter()
        .enumerate()
    {
        let target = format!("pad{i}");
        out.push_str("{\n\"classname\" \"trigger_push\"\n");
        let _ = writeln!(out, "\"target\" \"{target}\"");
        b([1112.0, y - 40.0, 4.0], [1192.0, y + 40.0, 36.0], TRIGGER).write(&mut out);
        out.push_str("}\n");
        let mut k = at("target_position", [1152.0, land, GANTRY + 96.0]);
        k.push(("targetname", target));
        entity(&mut out, &k);
    }
    // warm light from the slag, low in the channel, clear of the bridge
    for x in [960.0, 1344.0] {
        entity(
            &mut out,
            &[
                ("classname", s("light")),
                ("origin", format!("{x} 768 -12")),
                ("light", s("220")),
                ("_color", s("1 0.5 0.18")),
            ],
        );
    }
    // the work lamps: spotlights down onto the gantries and the floor
    for (i, [x, y]) in LAMPS.into_iter().enumerate() {
        let target = format!("lamp{i}");
        let (floor, light, radius) = if y < GANTRY_DEPTH || y > SIZE[1] - GANTRY_DEPTH {
            (GANTRY, "420", "150")
        } else {
            (0.0, "1400", "240")
        };
        entity(
            &mut out,
            &[
                ("classname", s("light")),
                ("origin", format!("{x} {y} {}", SIZE[2] - 64.0)),
                ("light", s(light)),
                ("_color", s("1 0.86 0.68")),
                ("target", target.clone()),
                ("radius", s(radius)),
            ],
        );
        let mut k = at("info_null", [x, y, floor]);
        k.push(("targetname", target));
        entity(&mut out, &k);
    }
    // under the gantries: warm lamps on their undersides
    for x in [768.0, 1152.0, 1536.0] {
        for y in [96.0, SIZE[1] - 96.0] {
            entity(&mut out, &[("classname", s("light")), ("origin", format!("{x} {y} {}", GANTRY - 40.0)), ("light", s("260")), ("_color", s("1 0.82 0.6"))]);
        }
    }
    // cold fill under the skylights, and on the casting floor's ends
    for x in [320.0, east(320.0)] {
        entity(
            &mut out,
            &[
                ("classname", s("light")),
                ("origin", format!("{x} 768 330")),
                ("light", s("320")),
                ("_color", s("0.7 0.8 1")),
            ],
        );
    }
    for (x, y) in [
        (760.0, 560.0),
        (east(760.0), 976.0),
        (760.0, 976.0),
        (east(760.0), 560.0),
    ] {
        entity(
            &mut out,
            &[
                ("classname", s("light")),
                ("origin", format!("{x} {y} 180")),
                ("light", s("120")),
                ("_color", s("0.8 0.85 1")),
            ],
        );
    }
    // GPU particles: sparks over the slag, dust in the skylights' beams
    for x in [1000.0, 1300.0] {
        entity(
            &mut out,
            &[
                ("classname", s("fx_particles")),
                ("kind", s("sparks")),
                ("origin", format!("{x} 768 0")),
                ("count", s("80")),
                ("period", s("3")),
            ],
        );
    }
    for x in [320.0, east(320.0)] {
        entity(
            &mut out,
            &[
                ("classname", s("fx_particles")),
                ("kind", s("dust")),
                ("origin", format!("{x} 768 260")),
                ("radius", s("120")),
                ("count", s("400")),
            ],
        );
    }
    // decals: scorch along the channel's lips, stripes at the stairs' feet
    for x in [940.0, 1360.0] {
        for y in [CHANNEL.1[0] - 48.0, CHANNEL.1[1] + 48.0] {
            entity(
                &mut out,
                &[
                    ("classname", s("fx_decal")),
                    ("kind", s("scorch")),
                    ("origin", format!("{x} {y} 0")),
                    ("size", s("128 96 24")),
                    ("angle", format!("{}", (x + y) % 90.0)),
                ],
            );
        }
    }
    for x in [WEST_EDGE + 248.0, east(WEST_EDGE + 248.0)] {
        for y in [352.0, 1184.0] {
            entity(
                &mut out,
                &[
                    ("classname", s("fx_decal")),
                    ("kind", s("stripes")),
                    ("origin", format!("{x} {y} 0")),
                    ("size", s("32 192 24")),
                ],
            );
        }
    }
    out
}

/// The shader script: the sky (cold daylight through the skylights), the
/// slag (molten, self-lit, burns), the jump pads' trigger.
pub fn shader_text() -> String {
    "// Ferrovane, the Pour Hall: generated by fv-content (crates/fv-content/src/arena.rs)
textures/fv/sky
{
	qer_editorimage env/fv/sky_up.tga
	surfaceparm sky
	surfaceparm noimpact
	surfaceparm nolightmap
	surfaceparm nomarks
	// sun: colour, intensity, yaw, elevation
	q3map_sun 0.78 0.86 1 90 200 64
	q3map_surfacelight 60
	q3map_lightsubdivide 128
	skyparms env/fv/sky - -
}

textures/fv/slag
{
	qer_editorimage textures/fv/slag.tga
	surfaceparm lava
	surfaceparm nolightmap
	surfaceparm nomarks
	q3map_surfacelight 300
	q3map_lightsubdivide 64
	cull disable
	{
		map textures/fv/slag.tga
		tcMod scroll 0.02 0.005
		tcMod turb 0 0.03 0 0.1
	}
}

textures/fv/lamp
{
	qer_editorimage textures/fv/lamp.tga
	surfaceparm nolightmap
	surfaceparm nomarks
	{
		map textures/fv/lamp.tga
	}
}

textures/fv/trigger
{
	surfaceparm nodraw
	surfaceparm noimpact
	surfaceparm nonsolid
	surfaceparm nolightmap
}
"
    .to_owned()
}

/// Steel darkened by the heat: blue-violet to straw temper colours in
/// bands, soot, and a hammered relief; metal, fairly rough.
pub fn scorched_steel(size: usize) -> Material {
    let height = |u: f32, v: f32| fbm(u, v, 24, 3, 71) * 0.4 + (value(u, v, 96, 72) - 0.5) * 0.15;
    Material {
        name: "scorched_steel",
        albedo: Rgba::from_fn(size, size, |u, v| {
            let band = (fbm(u * 0.5, v, 3, 3, 73) * 6.0).sin() * 0.5 + 0.5;
            let soot = (fbm(u, v, 6, 4, 74) - 0.45).max(0.0) * 1.6;
            let temper = [0.42 + 0.14 * band, 0.38 + 0.06 * band, 0.40 - 0.12 * band];
            let g = (1.0 - soot).max(0.25);
            [temper[0] * g, temper[1] * g, temper[2] * g, 1.0]
        }),
        normal: normal_map(size, size, 2.5, height),
        orm: Rgba::from_fn(size, size, |u, v| {
            let soot = (fbm(u, v, 6, 4, 74) - 0.45).max(0.0) * 1.6;
            [
                1.0,
                (0.45 + 0.4 * soot).min(0.95),
                if soot > 0.35 { 0.0 } else { 1.0 },
                1.0,
            ]
        }),
    }
}

/// Molten slag: a bright orange-yellow melt under a dark crust that
/// breaks into floating plates; drawn self-lit (no lightmap).
pub fn slag(size: usize) -> Rgba {
    Rgba::from_fn(size, size, |u, v| {
        let crust = fbm(u, v, 6, 4, 81);
        let cracks = (1.0 - ((value(u, v, 24, 82) - 0.5).abs() * 9.0).min(1.0)).powf(2.0);
        let hot = ((0.62 - crust) * 3.0).clamp(0.0, 1.0).max(cracks);
        let c = [
            0.16 + 0.84 * hot,
            0.05 + 0.55 * hot * hot,
            0.02 + 0.12 * hot * hot * hot,
        ];
        [c[0], c[1], c[2], 1.0]
    })
}

/// A work lamp's face: a warm white diffuser behind a wire guard;
/// drawn self-lit.
pub fn lamp(size: usize) -> Rgba {
    Rgba::from_fn(size, size, |u, v| {
        let wire = |t: f32| ((t * 4.0).fract() - 0.5).abs() < 0.04;
        let edge = u.min(v).min(1.0 - u).min(1.0 - v);
        if wire(u) || wire(v) || edge < 0.06 {
            return [0.12, 0.11, 0.1, 1.0];
        }
        let glow = 1.0 - 0.25 * (((u - 0.5).powi(2) + (v - 0.5).powi(2)) * 4.0);
        [glow, 0.9 * glow, 0.74 * glow, 1.0]
    })
}

/// The sky through the skylights: a pale, cold overcast, brighter towards
/// the sun.
pub fn sky_images(size: usize) -> Vec<(&'static str, Rgba)> {
    let side = |_: f32, v: f32| {
        let up = 1.0 - v * 2.0;
        if up < 0.0 {
            return [0.2, 0.21, 0.23, 1.0];
        }
        let t = up.powf(0.7);
        [0.82 - 0.3 * t, 0.86 - 0.22 * t, 0.92 - 0.1 * t, 1.0]
    };
    let mut v: Vec<(&'static str, Rgba)> = ["rt", "bk", "lf", "ft"]
        .into_iter()
        .map(|s| (s, Rgba::from_fn(size, size, side)))
        .collect();
    v.push((
        "up",
        Rgba::from_fn(size, size, |u, w| {
            let cloud = fbm(u, w, 5, 4, 91);
            let g = 0.6 + 0.25 * cloud;
            [g * 0.92, g * 0.96, g, 1.0]
        }),
    ));
    v.push((
        "dn",
        Rgba::from_fn(size, size, |_, _| [0.15, 0.15, 0.16, 1.0]),
    ));
    v
}

/// The world's materials with normal and ORM maps.
fn world(size: usize) -> Vec<Material> {
    vec![
        materials::concrete(size),
        materials::metal_panel(size),
        materials::painted_metal(size),
        scorched_steel(size),
    ]
}

/// What [`build`] wrote.
pub struct Built {
    pub bsp: PathBuf,
}

/// Writes the arena's textures, shaders and compiled map into the game
/// directory `game` (`ferrovane/`). q3map is run in a scratch tree under
/// `scratch` (it finds the game directory by a `quake` in the path); the
/// `.bsp` is copied to `game/maps/`. With `light` false, vis and light are
/// skipped (fast, for tests). `size` is the world textures' size.
pub fn build(game: &Path, scratch: &Path, size: usize, light: bool) -> Result<Built, String> {
    let tree = scratch.join("quake3").join("baseq3");
    let mut files: Vec<(String, Vec<u8>)> = Vec::new();
    for m in world(size) {
        files.push((format!("textures/fv/{}.tga", m.name), m.albedo.tga()));
        files.push((format!("textures/fv/{}_n.png", m.name), m.normal.png()));
        files.push((format!("textures/fv/{}_orm.png", m.name), m.orm.png()));
    }
    files.push(("textures/fv/slag.tga".to_owned(), slag(size).tga()));
    files.push(("textures/fv/lamp.tga".to_owned(), lamp(64).tga()));
    for (s, img) in sky_images(256) {
        files.push((format!("env/fv/sky_{s}.tga"), img.tga()));
    }
    files.push((
        "scripts/fv_arena.shader".to_owned(),
        shader_text().into_bytes(),
    ));
    let write = |dir: &Path, rel: &str, bytes: &[u8]| -> Result<(), String> {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::write(&p, bytes).map_err(|e| format!("{}: {e}", p.display()))
    };
    for (rel, bytes) in &files {
        write(&tree, rel, bytes)?;
        write(game, rel, bytes)?;
    }
    write(&tree, "scripts/shaderlist.txt", b"fv_arena\n")?;
    let map = tree.join(format!("maps/{MAP}.map"));
    write(&tree, &format!("maps/{MAP}.map"), map_text().as_bytes())?;
    let mp = map.to_string_lossy().into_owned();
    q3_map::bsp::main(std::slice::from_ref(&mp)).map_err(|e| format!("q3map: {}", e.0))?;
    if light {
        q3_map::vis::main(std::slice::from_ref(&mp)).map_err(|e| format!("q3map -vis: {}", e.0))?;
        let args: Vec<String> = ["-extra", "-dirty"]
            .iter()
            .map(|s| s.to_string())
            .chain([mp.clone()])
            .collect();
        q3_map::light::main(&args).map_err(|e| format!("q3map -light: {}", e.0))?;
    }
    // the bots' navigation (bspc), next to the .bsp
    let bsp = map.with_extension("bsp").to_string_lossy().into_owned();
    q3_map::aas::main(&["-bsp2aas".to_owned(), bsp]).map_err(|e| format!("bspc: {}", e.0))?;
    let aas = map.with_extension("aas");
    let dst = game.join(format!("maps/{MAP}.aas"));
    std::fs::create_dir_all(dst.parent().unwrap()).map_err(|e| e.to_string())?;
    std::fs::copy(&aas, &dst).map_err(|e| format!("{}: {e}", aas.display()))?;
    let src = map.with_extension("bsp");
    let bsp = game.join(format!("maps/{MAP}.bsp"));
    std::fs::create_dir_all(bsp.parent().unwrap()).map_err(|e| e.to_string())?;
    std::fs::copy(&src, &bsp).map_err(|e| format!("{}: {e}", src.display()))?;
    Ok(Built { bsp })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The map compiles (BSP stage only), and the views, spawns and items
    /// are inside the hall.
    #[test]
    fn compiles() {
        let dir = std::env::temp_dir().join(format!("fv-arena-{}", std::process::id()));
        let built = build(&dir.join("ferrovane"), &dir.join("scratch"), 16, false).unwrap();
        let bsp = std::fs::read(&built.bsp).unwrap();
        assert_eq!(&bsp[..4], b"IBSP");
        let inside = |p: [f32; 3]| {
            p[0] > 0.0
                && p[0] < SIZE[0]
                && p[1] > 0.0
                && p[1] < SIZE[1]
                && p[2] > 0.0
                && p[2] < SIZE[2]
        };
        for v in VIEWS {
            assert!(inside([v[0], v[1], v[2]]), "{v:?}");
        }
        for s in spawns() {
            assert!(inside([s[0], s[1], s[2]]), "{s:?}");
        }
        for (c, p) in items() {
            assert!(inside(p), "{c} {p:?}");
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Every pickup is one of Ferrovane's; the six weapons are all there.
    #[test]
    fn items_are_ferrovanes() {
        let known: Vec<&str> = q3_bg::fv_items::FV_ITEMLIST
            .iter()
            .filter_map(|i| i.classname)
            .collect();
        for (c, _) in items() {
            assert!(known.contains(&c), "{c}");
        }
        for w in [
            "weapon_pulse_carbine",
            "weapon_scatter_coil",
            "weapon_slag_lobber",
            "weapon_arc_welder",
            "weapon_coil_lance",
        ] {
            assert!(items().iter().any(|(c, _)| *c == w), "{w}");
        }
    }
}
