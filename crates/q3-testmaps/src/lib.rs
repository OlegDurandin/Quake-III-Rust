//! Our own test maps and golden files: the behaviour lock of the game
//! (stage 1 of the renderer replacement, see AUDIT.md).
//!
//! The maps are generated in code ([`MapBuilder`]) and compiled with the
//! Rust `q3map` BSP stage ([`compile`]), so the tests that use them need
//! no retail data. They contain only our own brushes, entities and the
//! shader script [`SHADERS`]; no Quake III assets.
//!
//! [`golden`] compares a test's text output with a file checked into the
//! repository. With `Q3_BLESS=1` it writes the file instead. A golden file
//! records how the game behaves today: the physics and game logic are
//! frozen, so any change that alters them fails a test.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

pub mod maps;

/// A point or direction in map units.
pub type V3 = [f64; 3];

/// Our shader script: only the surface and content flags `q3map` bakes
/// into the BSP. No images; the renderer would draw the default image.
pub const SHADERS: &str = r#"
textures/testmaps/solid
{
}

textures/testmaps/water
{
	surfaceparm water
	surfaceparm trans
	surfaceparm nonsolid
}

textures/testmaps/slime
{
	surfaceparm slime
	surfaceparm trans
	surfaceparm nonsolid
}

textures/testmaps/lava
{
	surfaceparm lava
	surfaceparm trans
	surfaceparm nonsolid
}

textures/testmaps/trigger
{
	surfaceparm nodraw
	surfaceparm nonsolid
	surfaceparm trans
}

textures/testmaps/clip
{
	surfaceparm nodraw
	surfaceparm playerclip
	surfaceparm nonsolid
	surfaceparm trans
}

textures/testmaps/nodamage
{
	surfaceparm nodamage
}

textures/testmaps/slick
{
	surfaceparm slick
}
"#;

/// The surface of a brush: one shader of [`SHADERS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Surface {
    Solid,
    Water,
    Slime,
    Lava,
    Trigger,
    Clip,
    NoDamage,
    Slick,
}

impl Surface {
    fn shader(self) -> &'static str {
        match self {
            Surface::Solid => "testmaps/solid",
            Surface::Water => "testmaps/water",
            Surface::Slime => "testmaps/slime",
            Surface::Lava => "testmaps/lava",
            Surface::Trigger => "testmaps/trigger",
            Surface::Clip => "testmaps/clip",
            Surface::NoDamage => "testmaps/nodamage",
            Surface::Slick => "testmaps/slick",
        }
    }
}

/// A convex brush: planes as (outward unit normal, distance), the brush
/// being where `normal · p <= dist` for all of them.
#[derive(Debug, Clone)]
pub struct Brush {
    pub planes: Vec<(V3, f64)>,
    pub surface: Surface,
}

impl Brush {
    /// An axis-aligned box.
    pub fn cuboid(min: V3, max: V3, surface: Surface) -> Brush {
        let mut planes = Vec::new();
        for i in 0..3 {
            let mut n = [0.0; 3];
            n[i] = 1.0;
            planes.push((n, max[i]));
            n[i] = -1.0;
            planes.push((n, -min[i]));
        }
        Brush { planes, surface }
    }

    /// A ramp along +x: the box `min..max` cut by the plane rising from
    /// `(min.x, min.z)` to `(max.x, max.z)`, so its top is a slope of
    /// `atan((max.z - min.z) / (max.x - min.x))`.
    pub fn ramp_x(min: V3, max: V3, surface: Surface) -> Brush {
        let (l, h) = (max[0] - min[0], max[2] - min[2]);
        let len = (l * l + h * h).sqrt();
        let n = [-h / len, 0.0, l / len];
        let d = n[0] * min[0] + n[2] * min[2];
        Brush {
            planes: vec![
                ([0.0, 0.0, -1.0], -min[2]),
                ([1.0, 0.0, 0.0], max[0]),
                ([0.0, 1.0, 0.0], max[1]),
                ([0.0, -1.0, 0.0], -min[1]),
                (n, d),
            ],
            surface,
        }
    }

    /// The `.map` text: three points per plane, ordered so that q3map's
    /// `PlaneFromPoints` (normal = (p0 - p1) x (p2 - p1)) gives the
    /// outward normal.
    fn write(&self, out: &mut String) {
        out.push_str("{\n");
        for &(n, d) in &self.planes {
            let base = scale(n, d);
            // u perpendicular to n, v = n x u, so u x v = n
            let helper = if n[2].abs() < 0.9 { [0.0, 0.0, 1.0] } else { [1.0, 0.0, 0.0] };
            let u = normalize(cross(helper, n));
            let v = cross(n, u);
            let p0 = add(base, scale(u, 64.0));
            let p2 = add(base, scale(v, 64.0));
            let _ = writeln!(
                out,
                "{} {} {} {} 0 0 0 0.5 0.5 0 0 0",
                point(p0),
                point(base),
                point(p2),
                self.surface.shader()
            );
        }
        out.push_str("}\n");
    }
}

/// An entity: key/value pairs and, for brush entities, brushes.
#[derive(Debug, Clone, Default)]
pub struct Entity {
    pub keys: Vec<(String, String)>,
    pub brushes: Vec<Brush>,
}

impl Entity {
    pub fn new(classname: &str) -> Entity {
        Entity { keys: vec![("classname".into(), classname.into())], brushes: Vec::new() }
    }

    /// Adds a key.
    pub fn with(mut self, key: &str, value: impl ToString) -> Entity {
        self.keys.push((key.into(), value.to_string()));
        self
    }

    /// Adds `"origin" "x y z"`.
    pub fn at(self, o: V3) -> Entity {
        self.with("origin", format!("{} {} {}", o[0], o[1], o[2]))
    }

    /// Adds a brush (a brush entity such as a trigger).
    pub fn brush(mut self, b: Brush) -> Entity {
        self.brushes.push(b);
        self
    }
}

/// A map being built: the worldspawn and the other entities.
#[derive(Debug, Clone)]
pub struct MapBuilder {
    pub world: Entity,
    pub entities: Vec<Entity>,
}

impl Default for MapBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl MapBuilder {
    pub fn new() -> MapBuilder {
        MapBuilder { world: Entity::new("worldspawn"), entities: Vec::new() }
    }

    /// Adds a world brush.
    pub fn brush(&mut self, b: Brush) -> &mut Self {
        self.world.brushes.push(b);
        self
    }

    /// Adds an axis-aligned world box.
    pub fn cuboid(&mut self, min: V3, max: V3, surface: Surface) -> &mut Self {
        self.brush(Brush::cuboid(min, max, surface))
    }

    /// A sealed hollow box: floor, ceiling and four walls `t` thick around
    /// the inside `min..max`.
    pub fn hollow_box(&mut self, min: V3, max: V3, t: f64) -> &mut Self {
        let s = Surface::Solid;
        let (a, b) = (min, max);
        self.cuboid([a[0] - t, a[1] - t, a[2] - t], [b[0] + t, b[1] + t, a[2]], s);
        self.cuboid([a[0] - t, a[1] - t, b[2]], [b[0] + t, b[1] + t, b[2] + t], s);
        self.cuboid([a[0] - t, a[1] - t, a[2]], [a[0], b[1] + t, b[2]], s);
        self.cuboid([b[0], a[1] - t, a[2]], [b[0] + t, b[1] + t, b[2]], s);
        self.cuboid([a[0], a[1] - t, a[2]], [b[0], a[1], b[2]], s);
        self.cuboid([a[0], b[1], a[2]], [b[0], b[1] + t, b[2]], s)
    }

    /// Adds a point or brush entity.
    pub fn entity(&mut self, e: Entity) -> &mut Self {
        self.entities.push(e);
        self
    }

    /// The `.map` text.
    pub fn to_map(&self) -> String {
        let mut out = String::new();
        for e in std::iter::once(&self.world).chain(&self.entities) {
            out.push_str("{\n");
            for (k, v) in &e.keys {
                let _ = writeln!(out, "\"{k}\" \"{v}\"");
            }
            for b in &e.brushes {
                b.write(&mut out);
            }
            out.push_str("}\n");
        }
        out
    }
}

/// A compiled test map.
#[derive(Debug, Clone)]
pub struct Compiled {
    /// The `fs_basepath` holding `baseq3/maps/<name>.bsp` and a
    /// `baseq3/default.cfg` of our own, enough for the engine's filesystem.
    pub base_path: PathBuf,
    /// The `.bsp` file.
    pub bsp: PathBuf,
}

impl Compiled {
    /// The `.bsp` bytes.
    pub fn bsp_bytes(&self) -> Vec<u8> {
        std::fs::read(&self.bsp).expect("read the compiled bsp")
    }
}

/// Compiles map `name` (once per process) with the q3map BSP stage into a
/// temporary `quake3/baseq3/maps`. No vis or light: collision and the
/// game don't need them.
pub fn compile(name: &str, map: &MapBuilder) -> Compiled {
    static CACHE: OnceLock<Mutex<HashMap<String, Compiled>>> = OnceLock::new();
    let mut cache = CACHE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    if let Some(c) = cache.get(name) {
        return c.clone();
    }
    let base_path = std::env::temp_dir().join(format!("q3-testmaps-{}", std::process::id())).join("quake3");
    let game = base_path.join("baseq3");
    std::fs::create_dir_all(game.join("maps")).unwrap();
    std::fs::create_dir_all(game.join("scripts")).unwrap();
    std::fs::write(game.join("scripts/testmaps.shader"), SHADERS).unwrap();
    std::fs::write(game.join("scripts/shaderlist.txt"), "testmaps\n").unwrap();
    // the filesystem checks that the base game has a default.cfg
    std::fs::write(game.join("default.cfg"), "// q3-testmaps: no settings\n").unwrap();
    write_test_player(&game);
    let map_path = game.join(format!("maps/{name}.map"));
    std::fs::write(&map_path, map.to_map()).unwrap();
    q3_map::bsp::main(&[map_path.to_string_lossy().into_owned()])
        .unwrap_or_else(|e| panic!("q3map {name}: {}", e.0));
    let bsp = map_path.with_extension("bsp");
    assert!(bsp.is_file(), "q3map wrote no {}", bsp.display());
    let c = Compiled { base_path, bsp };
    cache.insert(name.into(), c.clone());
    c
}

/// The files the cgame checks for its default player model
/// (`DEFAULT_MODEL`, a name hard-coded in cg_local.h) before it will run:
/// the three skins, the animation config and the icon. All of them are
/// ours and minimal: one-frame animations, one-line skins, a 1x1 icon.
/// The `.md3` models are not here; the null renderer of the client tests
/// does not read them.
fn write_test_player(game: &Path) {
    let dir = game.join("models/players/sarge");
    std::fs::create_dir_all(&dir).unwrap();
    for part in ["lower", "upper", "head"] {
        std::fs::write(dir.join(format!("{part}_default.skin")), "testmaps_body,textures/testmaps/solid\n").unwrap();
    }
    // BOTH_DEATH1 .. LEGS_TURN: first frame, frame count, looping frames, fps
    let mut cfg = String::from("// q3-testmaps: one frame per animation\nsex m\n");
    for _ in 0..25 {
        cfg.push_str("0 1 0 10\n");
    }
    std::fs::write(dir.join("animation.cfg"), cfg).unwrap();
    // an uncompressed 1x1 32-bit TGA
    let mut tga = vec![0u8, 0, 2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 0, 1, 0, 32, 8];
    tga.extend_from_slice(&[128, 128, 128, 255]);
    std::fs::write(dir.join("icon_default.tga"), tga).unwrap();
}

/// Compares `actual` with the golden file `<dir>/golden/<name>.txt`
/// (`dir` is usually `concat!(env!("CARGO_MANIFEST_DIR"), "/tests")`).
/// With `Q3_BLESS=1` writes it instead. Panics on a difference, naming
/// the first differing line.
pub fn golden(dir: &str, name: &str, actual: &str) {
    let path = Path::new(dir).join("golden").join(format!("{name}.txt"));
    if std::env::var_os("Q3_BLESS").is_some_and(|v| v == "1") {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, actual).unwrap();
        return;
    }
    let expected = std::fs::read_to_string(&path)
        .unwrap_or_else(|_| panic!("no golden file {}; run with Q3_BLESS=1 to record it", path.display()));
    if expected != actual {
        let line = expected.lines().zip(actual.lines()).position(|(a, b)| a != b);
        let n = line.unwrap_or(expected.lines().count().min(actual.lines().count()));
        panic!(
            "{name}: behaviour changed at line {}\n expected: {:?}\n   actual: {:?}\n(golden file {})",
            n + 1,
            expected.lines().nth(n),
            actual.lines().nth(n),
            path.display()
        );
    }
}

fn point(p: V3) -> String {
    // integers where exact, else enough digits to round-trip the plane
    let f = |x: f64| {
        if (x - x.round()).abs() < 1e-9 { format!("{}", x.round() as i64) } else { format!("{x:.6}") }
    };
    format!("( {} {} {} )", f(p[0]), f(p[1]), f(p[2]))
}

fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scale(a: V3, s: f64) -> V3 {
    [a[0] * s, a[1] * s, a[2] * s]
}

fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn normalize(a: V3) -> V3 {
    let l = (a[0] * a[0] + a[1] * a[1] + a[2] * a[2]).sqrt();
    scale(a, 1.0 / l)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// q3map's PlaneFromPoints on our three points gives back the plane.
    #[test]
    fn plane_points_round_trip() {
        let b = Brush::ramp_x([0.0, -64.0, 0.0], [512.0, 64.0, 256.0], Surface::Solid);
        let mut s = String::new();
        b.write(&mut s);
        for (line, &(n, d)) in s.lines().skip(1).zip(&b.planes) {
            let nums: Vec<f64> = line
                .split(['(', ')'])
                .filter(|t| !t.trim().is_empty())
                .take(5)
                .filter(|t| t.trim().split(' ').count() == 3)
                .flat_map(|t| t.split_whitespace().map(|v| v.parse::<f64>().unwrap()).collect::<Vec<_>>())
                .collect();
            let p = |i: usize| [nums[i * 3], nums[i * 3 + 1], nums[i * 3 + 2]];
            let (p0, p1, p2) = (p(0), p(1), p(2));
            let got = normalize(cross(add(p0, scale(p1, -1.0)), add(p2, scale(p1, -1.0))));
            for k in 0..3 {
                assert!((got[k] - n[k]).abs() < 1e-6, "{line}: {got:?} vs {n:?}");
            }
            let dist = got[0] * p1[0] + got[1] * p1[1] + got[2] * p1[2];
            assert!((dist - d).abs() < 1e-3, "{line}");
        }
    }

    /// Every map of [`maps`] compiles and leaks nowhere.
    #[test]
    fn maps_compile() {
        for (name, map) in maps::all() {
            let c = compile(name, &map);
            let bytes = c.bsp_bytes();
            assert_eq!(&bytes[..4], b"IBSP", "{name}");
            let log = c.bsp.with_extension("lin");
            assert!(!log.exists(), "{name} leaks");
        }
    }
}
