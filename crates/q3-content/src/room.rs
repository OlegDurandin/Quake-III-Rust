//! The reference room (stage 4): a map made in code, compiled with the
//! Rust q3map (BSP, vis, light), with our materials and props.
//!
//! A hall 1024 x 768 x 320 units: concrete floor with a strip of glossy
//! tiles down the middle, plaster walls over a steel skirting, four steel
//! pillars, a raised tiled stage at the east end, a skylight letting the
//! sun in, two hanging lamps, crates and barrels in the corners, and two
//! rows of material spheres on pedestals (red dielectric and gold metal,
//! roughness 0.1 to 0.9). Everything in it is ours (ASSETS.md).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::image::Rgba;
use crate::materials::{self, Material};
use crate::props;

/// The map's name (`maps/refroom.bsp`).
pub const MAP: &str = "refroom";

/// Interior size in units.
pub const SIZE: [f32; 3] = [1024.0, 768.0, 320.0];

/// The skylight's opening in the ceiling, x and y.
pub const SKYLIGHT: ([f32; 2], [f32; 2]) = ([384.0, 256.0], [640.0, 512.0]);

/// The camera points of the before/after screenshots: x y z yaw (as
/// `setviewpos`), eye height 56 above the floor where standing.
pub const VIEWS: [[f32; 4]; 5] = [
    [48.0, 384.0, 72.0, 0.0],
    [512.0, 132.0, 72.0, 90.0],
    [300.0, 300.0, 72.0, 225.0],
    [760.0, 600.0, 72.0, 315.0],
    [900.0, 384.0, 112.0, 180.0],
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
        // (normal axis, sign): three points on the face, counter-clockwise
        // seen from outside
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
            let _ = writeln!(out, "{} {} {} {} 0 0 0 0.5 0.5 0 0 0", point(a), point(b), point(c), self.shader);
        }
        out.push_str("}\n");
    }
}

const CONCRETE: &str = "refroom/concrete";
const PLASTER: &str = "refroom/plaster";
const TILES: &str = "refroom/tiles";
const METAL: &str = "refroom/metal_panel";
const SKY: &str = "refroom/sky";

fn b(lo: [f32; 3], hi: [f32; 3], shader: &'static str) -> Brush {
    Brush { lo, hi, shader }
}

fn brushes() -> Vec<Brush> {
    let [w, d, h] = SIZE;
    let t = 16.0;
    let ([sx0, sy0], [sx1, sy1]) = SKYLIGHT;
    let mut v = vec![
        // floor: concrete around the tile strip (x 128..880, y 256..512)
        b([-t, -t, -t], [w + t, 256.0, 0.0], CONCRETE),
        b([-t, 512.0, -t], [w + t, d + t, 0.0], CONCRETE),
        b([-t, 256.0, -t], [128.0, 512.0, 0.0], CONCRETE),
        b([880.0, 256.0, -t], [w + t, 512.0, 0.0], CONCRETE),
        b([128.0, 256.0, -t], [880.0, 512.0, 0.0], TILES),
        // walls
        b([-t, -t, 0.0], [0.0, d + t, h], PLASTER),
        b([w, -t, 0.0], [w + t, d + t, h], PLASTER),
        b([0.0, -t, 0.0], [w, 0.0, h], PLASTER),
        b([0.0, d, 0.0], [w, d + t, h], PLASTER),
        // ceiling around the skylight
        b([-t, -t, h], [w + t, sy0, h + t], PLASTER),
        b([-t, sy1, h], [w + t, d + t, h + t], PLASTER),
        b([-t, sy0, h], [sx0, sy1, h + t], PLASTER),
        b([sx1, sy0, h], [w + t, sy1, h + t], PLASTER),
        // the skylight's shaft and its sky
        b([sx0 - t, sy0 - t, h + t], [sx1 + t, sy0, h + 96.0], PLASTER),
        b([sx0 - t, sy1, h + t], [sx1 + t, sy1 + t, h + 96.0], PLASTER),
        b([sx0 - t, sy0, h + t], [sx0, sy1, h + 96.0], PLASTER),
        b([sx1, sy0, h + t], [sx1 + t, sy1, h + 96.0], PLASTER),
        b([sx0 - t, sy0 - t, h + 96.0], [sx1 + t, sy1 + t, h + 96.0 + t], SKY),
        // the steel skirting
        b([0.0, 0.0, 0.0], [8.0, d, 40.0], METAL),
        b([w - 8.0, 0.0, 0.0], [w, d, 40.0], METAL),
        b([8.0, 0.0, 0.0], [w - 8.0, 8.0, 40.0], METAL),
        b([8.0, d - 8.0, 0.0], [w - 8.0, d, 40.0], METAL),
        // the stage at the east end, and its step
        b([880.0, 64.0, 0.0], [w - 8.0, d - 64.0, 32.0], TILES),
        b([864.0, 256.0, 0.0], [880.0, 512.0, 16.0], METAL),
    ];
    // pillars
    for (x, y) in [(256.0, 192.0), (768.0, 192.0), (256.0, 576.0), (768.0, 576.0)] {
        v.push(b([x - 24.0, y - 24.0, 0.0], [x + 24.0, y + 24.0, h], METAL));
    }
    // the spheres' pedestals
    for (x, y) in pedestals() {
        v.push(b([x - 16.0, y - 16.0, 0.0], [x + 16.0, y + 16.0, 32.0], METAL));
    }
    v
}

/// The pedestals: dielectric row at y 320, metal row at y 448.
fn pedestals() -> Vec<(f32, f32)> {
    let mut v = Vec::new();
    for y in [320.0, 448.0] {
        for i in 0..5 {
            v.push((320.0 + 96.0 * i as f32, y));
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

/// The `.map` file.
pub fn map_text() -> String {
    let mut out = String::from("// the reference room: generated by q3-content (crates/q3-content/src/room.rs)\n{\n\"classname\" \"worldspawn\"\n\"message\" \"Reference room\"\n\"_ambient\" \"10\"\n");
    for br in brushes() {
        br.write(&mut out);
    }
    out.push_str("}\n");
    let s = |v: &str| v.to_owned();
    for (o, a) in [("64 384 24", "0"), ("960 384 56", "180"), ("512 640 24", "270"), ("512 128 24", "90")] {
        entity(&mut out, &[("classname", s("info_player_deathmatch")), ("origin", s(o)), ("angle", s(a))]);
    }
    // the lamps: the light below each shade
    for x in [256.0, 768.0] {
        entity(&mut out, &[("classname", s("misc_prop")), ("model", s("models/refroom/lamp.glb")), ("origin", format!("{x} 384 300"))]);
        entity(&mut out, &[("classname", s("light")), ("origin", format!("{x} 384 272")), ("light", s("420")), ("_color", s("1 0.82 0.6"))]);
    }
    // cool fill light, away from the walls
    for (x, y) in [(512.0, 200.0), (512.0, 570.0)] {
        entity(&mut out, &[("classname", s("light")), ("origin", format!("{x} {y} 140")), ("light", s("200")), ("_color", s("0.7 0.8 1"))]);
    }
    // GPU particles: dust in the sunbeam under the skylight, sparks
    // falling from a broken fitting over the stage
    entity(&mut out, &[("classname", s("fx_particles")), ("kind", s("dust")), ("origin", s("560 384 150")), ("radius", s("130")), ("count", s("600"))]);
    entity(&mut out, &[("classname", s("fx_particles")), ("kind", s("sparks")), ("origin", s("930 220 316")), ("count", s("120")), ("period", s("2.5"))]);
    // decals: warning stripes before the stage's step, a scorch mark by
    // the barrels, grime on the floor and the wall by the crates
    entity(&mut out, &[("classname", s("fx_decal")), ("kind", s("stripes")), ("origin", s("840 384 0")), ("size", s("40 256 24"))]);
    entity(&mut out, &[("classname", s("fx_decal")), ("kind", s("scorch")), ("origin", s("660 620 0")), ("size", s("120 120 24")), ("angle", s("20"))]);
    entity(&mut out, &[("classname", s("fx_decal")), ("kind", s("grime")), ("origin", s("120 120 0")), ("size", s("200 200 24"))]);
    entity(&mut out, &[("classname", s("fx_decal")), ("kind", s("grime")), ("origin", s("0 180 40")), ("size", s("160 96 24")), ("angles", s("-90 0 0")), ("strength", s("0.8"))]);
    // crates in the south-west corner, barrels in the north-east
    let prop = |out: &mut String, model: &str, o: [f32; 3], yaw: f32| {
        entity(out, &[("classname", s("misc_prop")), ("model", format!("models/refroom/{model}.glb")), ("origin", format!("{} {} {}", o[0], o[1], o[2])), ("angle", format!("{yaw}"))]);
    };
    prop(&mut out, "crate", [56.0, 56.0, 0.0], 0.0);
    prop(&mut out, "crate", [112.0, 60.0, 0.0], 12.0);
    prop(&mut out, "crate", [62.0, 112.0, 0.0], -8.0);
    prop(&mut out, "crate", [64.0, 64.0, 48.0], 30.0);
    prop(&mut out, "barrel", [720.0, 712.0, 0.0], 0.0);
    prop(&mut out, "barrel", [752.0, 690.0, 0.0], 40.0);
    prop(&mut out, "barrel", [700.0, 680.0, 0.0], 75.0);
    for (i, (x, y)) in pedestals().into_iter().enumerate() {
        let kind = if y < 400.0 { "d" } else { "m" };
        prop(&mut out, &format!("sphere_{kind}{}", i % 5), [x, y, 32.0], 0.0);
    }
    out
}

/// The shader script: the sky (sun and sky light), the lamp bulbs' glow.
/// The world's materials need none: a lightmapped texture without a
/// script gets the default shader, and its material maps by name.
pub fn shader_text() -> String {
    "// the reference room: generated by q3-content (crates/q3-content/src/room.rs)
textures/refroom/sky
{
	qer_editorimage env/refroom/sky_up.tga
	surfaceparm sky
	surfaceparm noimpact
	surfaceparm nolightmap
	surfaceparm nomarks
	// sun: colour, intensity, yaw, elevation
	q3map_sun 1 0.92 0.8 260 35 62
	q3map_surfacelight 80
	q3map_lightsubdivide 128
	skyparms env/refroom/sky - -
}

models/refroom/lamp_glass
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 1 0.9 0.72 )
	}
}
"
    .to_owned()
}

/// The sky box: a clear afternoon sky, brighter towards the horizon,
/// the ground below dark.
pub fn sky_images(size: usize) -> Vec<(&'static str, Rgba)> {
    let side = |_: f32, v: f32| {
        // v 0 at the top of a side face (zenith side) to 1 (nadir side)
        let up = 1.0 - v * 2.0;
        if up < 0.0 {
            let g = 0.18 + 0.05 * up;
            return [g, g * 0.95, g * 0.9, 1.0];
        }
        let t = up.powf(0.6);
        let horizon = [0.78, 0.83, 0.9];
        let zenith = [0.32, 0.48, 0.78];
        [horizon[0] + (zenith[0] - horizon[0]) * t, horizon[1] + (zenith[1] - horizon[1]) * t, horizon[2] + (zenith[2] - horizon[2]) * t, 1.0]
    };
    let mut v = Vec::new();
    for s in ["rt", "bk", "lf", "ft"] {
        v.push((s, Rgba::from_fn(size, size, side)));
    }
    v.push(("up", Rgba::from_fn(size, size, |u, w| {
        let r = ((u - 0.5).powi(2) + (w - 0.5).powi(2)).sqrt() * 2.0;
        let t = 1.0 - r.min(1.0) * 0.35;
        [0.32 + (0.5 - 0.32) * (1.0 - t), 0.48 + (0.6 - 0.48) * (1.0 - t), 0.78 + (0.85 - 0.78) * (1.0 - t), 1.0]
    })));
    v.push(("dn", Rgba::from_fn(size, size, |_, _| [0.13, 0.12, 0.11, 1.0])));
    v
}

/// What [`build`] wrote.
pub struct Built {
    /// The directory to give the engine as `fs_homepath` (it holds
    /// `baseq3/`).
    pub home: PathBuf,
    pub bsp: PathBuf,
}

/// Writes the room's files under `out/quake3/baseq3/` (q3map finds the
/// game directory by the `quake` in the path) and compiles the map. With
/// `light` false, the light stage is skipped (fast, for tests: no
/// lightmaps). `size` is the world textures' size.
pub fn build(out: &Path, size: usize, light: bool) -> Result<Built, String> {
    let home = out.join("quake3");
    let game = home.join("baseq3");
    let w = |rel: &str, bytes: &[u8]| -> Result<(), String> {
        let p = game.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
        std::fs::write(&p, bytes).map_err(|e| format!("{}: {e}", p.display()))
    };
    let world: Vec<Material> = materials::world(size);
    for m in &world {
        w(&format!("textures/refroom/{}.tga", m.name), &m.albedo.tga())?;
        w(&format!("textures/refroom/{}_n.png", m.name), &m.normal.png())?;
        w(&format!("textures/refroom/{}_orm.png", m.name), &m.orm.png())?;
    }
    for (s, img) in sky_images(256) {
        w(&format!("env/refroom/sky_{s}.tga"), &img.tga())?;
    }
    let find = |n: &str| world.iter().find(|m| m.name == n).unwrap();
    let enamel = materials::enamel(size / 2);
    for p in props::all(find("wood"), find("painted_metal"), &enamel) {
        w(&format!("models/refroom/{}.glb", p.name), &p.glb)?;
    }
    w("scripts/refroom.shader", shader_text().as_bytes())?;
    w("scripts/shaderlist.txt", b"refroom\n")?;
    let map = game.join(format!("maps/{MAP}.map"));
    w(&format!("maps/{MAP}.map"), map_text().as_bytes())?;
    let mp = map.to_string_lossy().into_owned();
    q3_map::bsp::main(std::slice::from_ref(&mp)).map_err(|e| format!("q3map: {}", e.0))?;
    if light {
        q3_map::vis::main(std::slice::from_ref(&mp)).map_err(|e| format!("q3map -vis: {}", e.0))?;
        // no -bounce: the port's radiosity leaves blotches on large walls
        let args: Vec<String> = ["-extra", "-dirty"].iter().map(|s| s.to_string()).chain([mp.clone()]).collect();
        q3_map::light::main(&args).map_err(|e| format!("q3map -light: {}", e.0))?;
    }
    let bsp = map.with_extension("bsp");
    if !bsp.is_file() {
        return Err(format!("q3map wrote no {}", bsp.display()));
    }
    Ok(Built { home, bsp })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The map compiles (BSP stage only) and has its props, spawns and
    /// sky; the views are inside the hall.
    #[test]
    fn compiles() {
        let dir = std::env::temp_dir().join(format!("q3-content-{}", std::process::id()));
        let built = build(&dir, 16, false).unwrap();
        let bsp = std::fs::read(&built.bsp).unwrap();
        assert_eq!(&bsp[..4], b"IBSP");
        let text = map_text();
        assert_eq!(text.matches("misc_prop").count(), 2 + 4 + 3 + 10);
        assert_eq!(text.matches("info_player_deathmatch").count(), 4);
        for v in VIEWS {
            assert!(v[0] > 0.0 && v[0] < SIZE[0] && v[1] > 0.0 && v[1] < SIZE[1] && v[2] < SIZE[2]);
        }
        let _ = std::fs::remove_dir_all(dir);
    }
}
