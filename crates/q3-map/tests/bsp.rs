//! The q3map BSP stage (`q3map <file.map>`) against the reference C
//! q3map, plus self-contained checks of leaks and misc_models.
//!
//! The C comparisons need the C binary built by `maps/tools/build-tools.sh`
//! (`target/map-tools/bin/q3map`, or `$Q3MAP_C_BIN`) and, for the rq3dm*
//! maps, the generated game data (`target/maps/quake3/baseq3`, or
//! `$Q3MAP_GAMEDIR`: a directory holding `maps/`, `scripts/`,
//! `textures/`, `models/`). Each part skips silently when its inputs are
//! absent. Every compile runs in its own temporary game directory, never in
//! the data directory.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Instant;

use q3_common::cm::ClipMap;
use q3_common::cvar::Cvars;
use q3_map::bspfile::{BspFile, MST_TRIANGLE_SOUP};
use q3_shared::math::Vec3;
use q3_shared::surfaceflags::{MASK_ALL, MASK_PLAYERSOLID, MASK_SHOT, MASK_SOLID};

const RUST_Q3MAP: &str = env!("CARGO_BIN_EXE_q3map");

fn repo_path(rel: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..").join(rel)
}

/// The reference C q3map, if built.
fn c_q3map() -> Option<PathBuf> {
    let p = std::env::var_os("Q3MAP_C_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| repo_path("target/map-tools/bin/q3map"));
    p.is_file().then_some(p)
}

/// The generated game data holding `maps/<map>.map`, if present.
fn game_data(map: &str) -> Option<PathBuf> {
    let p = std::env::var_os("Q3MAP_GAMEDIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| repo_path("target/maps/quake3/baseq3"));
    p.join("maps").join(format!("{map}.map")).is_file().then_some(p)
}

/// A temporary `<root>/quake3/baseq3/maps` (q3map derives the game
/// directory from the `quake` in the map path). The root is removed on drop.
struct GameDir {
    root: PathBuf,
}

impl GameDir {
    fn new(tag: &str) -> GameDir {
        let root = std::env::temp_dir().join(format!("q3map-bsp-test-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("quake3/baseq3/maps")).unwrap();
        GameDir {
            root: std::fs::canonicalize(root).unwrap(),
        }
    }

    fn base(&self) -> PathBuf {
        self.root.join("quake3/baseq3")
    }

    fn maps(&self) -> PathBuf {
        self.base().join("maps")
    }

    /// Links the data's `scripts`, `textures`, `models` and `env`.
    fn link_data(&self, data: &Path) {
        for d in ["scripts", "textures", "models", "env"] {
            if data.join(d).exists() {
                std::os::unix::fs::symlink(data.join(d), self.base().join(d)).unwrap();
            }
        }
    }

    /// Runs `q3map args... <map>.map` in `maps/`.
    fn run(&self, exe: &Path, args: &[&str], map: &str) -> Output {
        Command::new(exe)
            .args(args)
            .arg(format!("{map}.map"))
            .current_dir(self.maps())
            .output()
            .unwrap()
    }

    fn read(&self, file: &str) -> Option<Vec<u8>> {
        std::fs::read(self.maps().join(file)).ok()
    }

    /// stdout with the root replaced and the timing line dropped.
    fn log(&self, out: &Output) -> String {
        String::from_utf8_lossy(&out.stdout)
            .replace(&*self.root.to_string_lossy(), "<root>")
            .lines()
            .filter(|l| !l.contains("seconds elapsed"))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

impl Drop for GameDir {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
}

/// Lump by lump comparison first (for a readable failure), then bytes.
fn assert_same_bsp(name: &str, c: &[u8], r: &[u8]) {
    let cb = BspFile::load(c).unwrap();
    let rb = BspFile::load(r).unwrap();
    assert_eq!(cb.entities, rb.entities, "{name}: entities");
    assert_eq!(cb.shaders, rb.shaders, "{name}: shaders");
    assert_eq!(cb.planes, rb.planes, "{name}: planes");
    assert_eq!(cb.brushes, rb.brushes, "{name}: brushes");
    assert_eq!(cb.brush_sides, rb.brush_sides, "{name}: brushsides");
    assert_eq!(cb.models, rb.models, "{name}: models");
    assert_eq!(cb.nodes, rb.nodes, "{name}: nodes");
    assert_eq!(cb.leafs, rb.leafs, "{name}: leafs");
    assert_eq!(cb.leaf_surfaces, rb.leaf_surfaces, "{name}: leafsurfaces");
    assert_eq!(cb.leaf_brushes, rb.leaf_brushes, "{name}: leafbrushes");
    assert_eq!(cb.fogs, rb.fogs, "{name}: fogs");
    assert_eq!(cb.surfaces, rb.surfaces, "{name}: drawsurfaces");
    assert_eq!(cb.draw_verts, rb.draw_verts, "{name}: drawverts");
    assert_eq!(cb.draw_indexes, rb.draw_indexes, "{name}: drawindexes");
    assert!(c == r, "{name}: same lumps but different bytes");
}

/// Compiles `map` from the game data with both tools; the .bsp, .prt and
/// verbose log must be identical.
fn compare_with_c(map: &str) {
    let (Some(cexe), Some(data)) = (c_q3map(), game_data(map)) else {
        return;
    };
    let mut logs = Vec::new();
    let mut outputs = Vec::new();
    for (tag, exe) in [("c", cexe.as_path()), ("rust", Path::new(RUST_Q3MAP))] {
        let g = GameDir::new(&format!("{map}-{tag}"));
        g.link_data(&data);
        std::fs::copy(data.join(format!("maps/{map}.map")), g.maps().join(format!("{map}.map"))).unwrap();
        let t = Instant::now();
        let out = g.run(exe, &["-v"], map);
        eprintln!("{map}: {tag} q3map {:.2}s", t.elapsed().as_secs_f64());
        assert!(out.status.success(), "{map}: {tag} q3map failed: {}", String::from_utf8_lossy(&out.stderr));
        logs.push(g.log(&out));
        outputs.push((g.read(&format!("{map}.bsp")).unwrap(), g.read(&format!("{map}.prt")).unwrap()));
    }
    assert_same_bsp(map, &outputs[0].0, &outputs[1].0);
    assert!(outputs[0].1 == outputs[1].1, "{map}: .prt files differ");
    assert_eq!(logs[0], logs[1], "{map}: verbose output");
    traces_match(map, &outputs[0].0, &outputs[1].0);
}

#[test]
fn rq3dm1_matches_c() {
    compare_with_c("rq3dm1");
}

#[test]
fn rq3dm2_matches_c() {
    compare_with_c("rq3dm2");
}

#[test]
fn rq3dm3_matches_c() {
    compare_with_c("rq3dm3");
}

/// xorshift64*.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * ((self.next() >> 40) as f32 / (1u64 << 24) as f32)
    }

    fn point(&mut self, mins: Vec3, maxs: Vec3) -> Vec3 {
        Vec3::new(
            self.range(mins[0], maxs[0]),
            self.range(mins[1], maxs[1]),
            self.range(mins[2], maxs[2]),
        )
    }
}

fn clip_map(name: &str, bsp: &[u8]) -> ClipMap {
    let mut cm = ClipMap::new(&mut Cvars::new());
    let bytes = bsp.to_vec();
    cm.load_map(&format!("maps/{name}.bsp"), false, move |_| Some(bytes)).unwrap();
    cm
}

/// Thousands of point and box traces (and point contents) through the
/// collision model loaded from each BSP must give identical results.
fn traces_match(name: &str, c: &[u8], r: &[u8]) {
    let mut cmc = clip_map(name, c);
    let mut cmr = clip_map(name, r);
    assert_eq!(cmc.num_inline_models(), cmr.num_inline_models());
    let world = BspFile::load(r).unwrap().models[0];
    let (mins, maxs) = (Vec3(world.mins), Vec3(world.maxs));
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let masks = [MASK_SOLID, MASK_PLAYERSOLID, MASK_SHOT, MASK_ALL];
    let (mut traces, mut hits) = (0, 0);
    for i in 0..6000 {
        let model = if i % 10 == 9 && cmr.num_inline_models() > 1 {
            cmr.inline_model(1 + (rng.next() % (cmr.num_inline_models() as u64 - 1)) as i32).unwrap()
        } else {
            0
        };
        let start = rng.point(mins, maxs);
        let end = rng.point(mins, maxs);
        let (bmins, bmaxs) = if i % 2 == 0 {
            (Vec3::ZERO, Vec3::ZERO)
        } else {
            let h = Vec3::new(rng.range(1.0, 32.0), rng.range(1.0, 32.0), rng.range(1.0, 48.0));
            (Vec3::new(-h[0], -h[1], -h[2]), h)
        };
        let mask = masks[i % masks.len()];
        let capsule = i % 7 == 3;
        let tc = cmc.box_trace(start, end, bmins, bmaxs, model, mask, capsule).unwrap();
        let tr = cmr.box_trace(start, end, bmins, bmaxs, model, mask, capsule).unwrap();
        assert_eq!(tc, tr, "{name}: trace {i} {start:?} -> {end:?}");
        traces += 1;
        hits += usize::from(tr.fraction < 1.0);
        assert_eq!(
            cmc.point_contents(start, model).unwrap(),
            cmr.point_contents(start, model).unwrap(),
            "{name}: point contents {start:?}"
        );
    }
    eprintln!("{name}: {traces} traces identical ({hits} hit something)");
}

// ---------------------------------------------------------------------------
// self-contained maps

/// An axial brush from `mins` to `maxs` in the q3 .map format (each plane
/// given by three points; the normal `(p0 - p1) x (p2 - p1)` points out).
fn box_brush(mins: [i32; 3], maxs: [i32; 3], tex: &str) -> String {
    let [x0, y0, z0] = mins;
    let [x1, y1, z1] = maxs;
    let planes = [
        [[x1, y1, z0], [x1, y0, z0], [x1, y0, z1]], // +x
        [[x0, y0, z0], [x0, y1, z0], [x0, y1, z1]], // -x
        [[x0, y1, z1], [x0, y1, z0], [x1, y1, z0]], // +y
        [[x1, y0, z0], [x0, y0, z0], [x0, y0, z1]], // -y
        [[x1, y0, z1], [x0, y0, z1], [x0, y1, z1]], // +z
        [[x0, y1, z0], [x0, y0, z0], [x1, y0, z0]], // -z
    ];
    let mut s = String::from("{\n");
    for p in planes {
        for v in p {
            s += &format!("( {} {} {} ) ", v[0], v[1], v[2]);
        }
        s += &format!("{tex} 0 0 0 0.5 0.5 0 0 0\n");
    }
    s + "}\n"
}

/// A 512x512x256 room with 16 unit walls; with `hole`, the +x wall has a
/// 64x64 opening.
fn room(hole: bool) -> String {
    let t = "base_wall/concrete";
    let mut s = String::from("{\n\"classname\" \"worldspawn\"\n");
    s += &box_brush([-272, -272, -16], [272, 272, 0], t); // floor
    s += &box_brush([-272, -272, 256], [272, 272, 272], t); // ceiling
    s += &box_brush([-272, -272, 0], [-256, 272, 256], t); // -x
    s += &box_brush([-256, -272, 0], [256, -256, 256], t); // -y
    s += &box_brush([-256, 256, 0], [256, 272, 256], t); // +y
    if hole {
        s += &box_brush([256, -256, 0], [272, -32, 256], t);
        s += &box_brush([256, 32, 0], [272, 256, 256], t);
        s += &box_brush([256, -32, 0], [272, 32, 64], t);
        s += &box_brush([256, -32, 128], [272, 32, 256], t);
    } else {
        s += &box_brush([256, -256, 0], [272, 256, 256], t); // +x
    }
    s += "}\n";
    s += "{\n\"classname\" \"info_player_deathmatch\"\n\"origin\" \"-128 0 32\"\n}\n";
    s += "{\n\"classname\" \"light\"\n\"origin\" \"0 0 192\"\n\"light\" \"300\"\n}\n";
    // a door, to have a submodel
    s += "{\n\"classname\" \"func_door\"\n\"angle\" \"90\"\n";
    s += &box_brush([-200, -64, 0], [-184, 64, 128], t);
    s += "}\n";
    s
}

/// A game directory with an empty shader list.
fn plain_game_dir(tag: &str) -> GameDir {
    let g = GameDir::new(tag);
    std::fs::create_dir_all(g.base().join("scripts")).unwrap();
    std::fs::write(g.base().join("scripts/shaderlist.txt"), "").unwrap();
    g
}

/// A leaking map is reported (and the .lin written) and compiled anyway
/// without a .prt; with `-leaktest` q3map stops with status 0 and writes no
/// .bsp. Same output and files as the C tool when it is available.
#[test]
fn leaking_map() {
    let mut results = Vec::new();
    let mut exes = vec![("rust", PathBuf::from(RUST_Q3MAP))];
    if let Some(c) = c_q3map() {
        exes.push(("c", c));
    }
    for (tag, exe) in &exes {
        let g = plain_game_dir(&format!("leak-{tag}"));
        std::fs::write(g.maps().join("leak.map"), room(true)).unwrap();

        let out = g.run(exe, &[], "leak");
        assert!(out.status.success(), "{tag}: {}", String::from_utf8_lossy(&out.stderr));
        let log = g.log(&out);
        assert!(log.contains("******* leaked *******"), "{tag}: {log}");
        let lin = g.read("leak.lin").expect(".lin written");
        let lin_text = String::from_utf8(lin.clone()).unwrap();
        assert!(lin_text.lines().count() >= 2, "{tag}: {lin_text}");
        for l in lin_text.lines() {
            assert_eq!(l.split(' ').filter_map(|f| f.parse::<f32>().ok()).count(), 3, "{tag}: {l}");
        }
        assert!(g.read("leak.prt").is_none(), "{tag}: no .prt for a leaking map");
        let bsp = g.read("leak.bsp").expect(".bsp written");

        // -leaktest aborts after the leak
        std::fs::remove_file(g.maps().join("leak.bsp")).unwrap();
        let out2 = g.run(exe, &["-leaktest"], "leak");
        assert!(out2.status.success(), "{tag}: -leaktest exit status");
        let log2 = g.log(&out2);
        assert!(log2.trim_end().ends_with("--- MAP LEAKED, ABORTING LEAKTEST ---"), "{tag}: {log2}");
        assert!(g.read("leak.bsp").is_none(), "{tag}: -leaktest writes no .bsp");
        assert!(g.read("leak.lin").unwrap() == lin, "{tag}: -leaktest .lin");

        // sealed, the same room does not leak
        std::fs::write(g.maps().join("sealed.map"), room(false)).unwrap();
        let out3 = g.run(exe, &["-leaktest"], "sealed");
        assert!(out3.status.success(), "{tag}");
        assert!(!g.log(&out3).contains("leaked"), "{tag}");
        assert!(g.read("sealed.lin").is_none() && g.read("sealed.prt").is_some(), "{tag}");
        let sealed = g.read("sealed.bsp").unwrap();
        results.push((log, lin, bsp, log2, g.log(&out3), sealed));
    }
    if let [r, c] = &results[..] {
        assert_eq!(r.0, c.0, "leak: output");
        assert!(r.1 == c.1, "leak: .lin files differ");
        assert_same_bsp("leak", &c.2, &r.2);
        assert_eq!(r.3, c.3, "leaktest: output");
        assert_eq!(r.4, c.4, "sealed: output");
        assert_same_bsp("sealed", &c.5, &r.5);
    }
}

/// A two-frame MD3 with one surface: a tetrahedron (4 verts, 4 triangles).
fn tetrahedron_md3() -> (Vec<u8>, Vec<[i16; 3]>, Vec<[i32; 3]>) {
    fn put_i32(b: &mut Vec<u8>, v: i32) {
        b.extend_from_slice(&v.to_le_bytes());
    }
    fn put_f32(b: &mut Vec<u8>, v: f32) {
        b.extend_from_slice(&v.to_le_bytes());
    }
    fn put_name(b: &mut Vec<u8>, s: &str, len: usize) {
        let mut n = s.as_bytes().to_vec();
        n.resize(len, 0);
        b.extend_from_slice(&n);
    }
    let xyz: Vec<[i16; 3]> = vec![[0, 0, 4096], [2048, 0, 0], [-1024, 1774, 0], [-1024, -1774, 0]];
    let tris: Vec<[i32; 3]> = vec![[0, 1, 2], [0, 2, 3], [0, 3, 1], [1, 3, 2]];
    let frames = 2;
    let ident = i32::from_le_bytes(*b"IDP3");
    let (header, frame, surf_header, shader) = (108, 56, 108, 68);
    let surf_len = surf_header + shader + 12 * tris.len() + 8 * xyz.len() + 8 * xyz.len() * frames;
    let ofs_surfaces = header + frame * frames;

    let mut b = Vec::new();
    put_i32(&mut b, ident);
    put_i32(&mut b, 15);
    put_name(&mut b, "tetra", 64);
    put_i32(&mut b, 0); // flags
    put_i32(&mut b, frames as i32);
    put_i32(&mut b, 0); // tags
    put_i32(&mut b, 1); // surfaces
    put_i32(&mut b, 0); // skins
    put_i32(&mut b, header as i32); // ofsFrames
    put_i32(&mut b, ofs_surfaces as i32); // ofsTags
    put_i32(&mut b, ofs_surfaces as i32);
    put_i32(&mut b, (ofs_surfaces + surf_len) as i32); // ofsEnd
    for f in 0..frames {
        for v in [-32.0, -32.0, 0.0, 32.0, 32.0, 64.0, 0.0, 0.0, 0.0, 64.0] {
            put_f32(&mut b, v);
        }
        put_name(&mut b, &format!("frame{f}"), 16);
    }
    assert_eq!(b.len(), ofs_surfaces);
    put_i32(&mut b, ident);
    put_name(&mut b, "tetra", 64);
    put_i32(&mut b, 0); // flags
    put_i32(&mut b, frames as i32);
    put_i32(&mut b, 1); // shaders
    put_i32(&mut b, xyz.len() as i32);
    put_i32(&mut b, tris.len() as i32);
    let ofs_tris = surf_header + shader;
    let ofs_st = ofs_tris + 12 * tris.len();
    let ofs_xyz = ofs_st + 8 * xyz.len();
    put_i32(&mut b, ofs_tris as i32);
    put_i32(&mut b, surf_header as i32); // ofsShaders
    put_i32(&mut b, ofs_st as i32);
    put_i32(&mut b, ofs_xyz as i32);
    put_i32(&mut b, surf_len as i32);
    put_name(&mut b, "models/tetra/skin", 64);
    put_i32(&mut b, 0);
    for t in &tris {
        for &i in t {
            put_i32(&mut b, i);
        }
    }
    for (i, _) in xyz.iter().enumerate() {
        put_f32(&mut b, i as f32 * 0.25);
        put_f32(&mut b, 1.0 - i as f32 * 0.25);
    }
    for f in 0..frames {
        for (i, v) in xyz.iter().enumerate() {
            for c in v {
                // the second frame is scaled, so only frame 0 must be used
                b.extend_from_slice(&(c / (f as i16 + 1)).to_le_bytes());
            }
            b.extend_from_slice(&((i as i16 * 37 + 5) << 4).to_le_bytes()); // lat/lng normal
        }
    }
    assert_eq!(b.len(), ofs_surfaces + surf_len);
    (b, xyz, tris)
}

/// misc_model entities become triangle soup draw surfaces with the model's
/// first frame moved to the origin and rotated by the angle; same BSP as
/// the C tool when it is available.
#[test]
fn misc_model_md3() {
    let (md3, xyz, tris) = tetrahedron_md3();
    let models = [([0.0f32, 0.0, 32.0], 0.0f32), ([100.0, -50.0, 16.0], 30.0), ([-100.0, 120.0, 8.0], 270.0)];
    let mut map = room(false);
    for (o, a) in models {
        map += &format!(
            "{{\n\"classname\" \"misc_model\"\n\"model\" \"models/tetra.md3\"\n\"origin\" \"{} {} {}\"\n\"angle\" \"{a}\"\n}}\n",
            o[0], o[1], o[2]
        );
    }
    let mut bsps = Vec::new();
    let mut exes = vec![("rust", PathBuf::from(RUST_Q3MAP))];
    if let Some(c) = c_q3map() {
        exes.push(("c", c));
    }
    for (tag, exe) in &exes {
        let g = plain_game_dir(&format!("md3-{tag}"));
        std::fs::create_dir_all(g.base().join("models")).unwrap();
        std::fs::write(g.base().join("models/tetra.md3"), &md3).unwrap();
        std::fs::write(g.maps().join("md3.map"), &map).unwrap();
        let out = g.run(exe, &["-v"], "md3");
        assert!(out.status.success(), "{tag}: {}", String::from_utf8_lossy(&out.stderr));
        let log = g.log(&out);
        assert!(log.contains("    3 triangle models\n"), "{tag}: {log}");
        assert!(log.contains("   12 triangle vertexes\n"), "{tag}: {log}");
        assert!(log.contains("   36 triangle indexes\n"), "{tag}: {log}");
        bsps.push((log, g.read("md3.bsp").unwrap()));
    }

    let bsp = BspFile::load(&bsps[0].1).unwrap();
    let soups: Vec<usize> = (0..bsp.surfaces.len())
        .filter(|&i| bsp.surfaces[i].surface_type == MST_TRIANGLE_SOUP)
        .collect();
    assert_eq!(soups.len(), models.len());
    for (&si, (origin, angle)) in soups.iter().zip(models) {
        let s = &bsp.surfaces[si];
        assert_eq!(bsp.shaders[s.shader_num as usize].name(), "models/tetra/skin");
        assert_eq!(s.lightmap_num, -1);
        let verts = &bsp.draw_verts[s.first_vert as usize..(s.first_vert + s.num_verts) as usize];
        let idx = &bsp.draw_indexes[s.first_index as usize..(s.first_index + s.num_indexes) as usize];
        assert_eq!(idx, tris.iter().flatten().copied().collect::<Vec<_>>());
        let (sin, cos) = (angle.to_radians().sin(), angle.to_radians().cos());
        for (v, x) in verts.iter().zip(&xyz) {
            let (x0, x1, x2) = (f32::from(x[0]) / 64.0, f32::from(x[1]) / 64.0, f32::from(x[2]) / 64.0);
            let want = [origin[0] + x0 * cos - x1 * sin, origin[1] + x0 * sin + x1 * cos, origin[2] + x2];
            for k in 0..3 {
                assert!((v.xyz[k] - want[k]).abs() < 1e-3, "{:?} vs {want:?}", v.xyz);
            }
        }
        // referenced from the leafs, so it is drawn
        assert!(bsp.leaf_surfaces.contains(&(si as i32)));
    }
    if let [(rlog, r), (clog, c)] = &bsps[..] {
        assert_eq!(rlog, clog, "md3: verbose output");
        assert_same_bsp("md3", c, r);
    }
}
