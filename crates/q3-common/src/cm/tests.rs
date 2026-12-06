//! Golden tests: the expected results were produced by the original C
//! `cm_*.c` (built with `-ffp-contract=off`) on the retail maps. They skip
//! silently when the game data is absent.

use super::*;
use q3_shared::surfaceflags::*;

fn pak0() -> Option<crate::fs::pk3::ZipArchive> {
    let pak = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../Quake-III-Arena/build/baseq3/pak0.pk3");
    crate::fs::pk3::ZipArchive::open(&pak).ok()
}

fn load(name: &str) -> Option<(ClipMap, i32)> {
    let zip = pak0()?;
    let mut cvars = Cvars::new();
    let mut cm = ClipMap::new(&mut cvars);
    let checksum = cm.load_map(name, false, |n| zip.find(n).and_then(|e| zip.read(e).ok())).expect("load");
    Some((cm, checksum))
}

struct Fields<'a>(std::str::SplitWhitespace<'a>);

impl Fields<'_> {
    fn s(&mut self) -> &str {
        self.0.next().expect("short line")
    }
    fn i(&mut self) -> i32 {
        self.s().parse().unwrap()
    }
    fn f(&mut self) -> f32 {
        f32::from_bits(u32::from_str_radix(self.s(), 16).unwrap())
    }
    fn v(&mut self) -> Vec3 {
        Vec3::new(self.f(), self.f(), self.f())
    }
    fn bar(&mut self) {
        assert_eq!(self.s(), "|");
    }
}

fn hexv(v: Vec3) -> String {
    format!("{:08x} {:08x} {:08x}", v[0].to_bits(), v[1].to_bits(), v[2].to_bits())
}

/// Formats a trace like the C harness prints it.
fn fmt_trace(t: &Trace) -> String {
    format!(
        "{:08x} {} {} {:08x} {} {} {} {}",
        t.fraction.to_bits(),
        hexv(t.endpos),
        hexv(t.plane.normal),
        t.plane.dist.to_bits(),
        t.allsolid as i32,
        t.startsolid as i32,
        t.contents,
        t.surface_flags
    )
}

fn run_golden(map: &str, golden: &str) {
    let Some((mut cm, checksum)) = load(&format!("maps/{map}.bsp")) else { return };
    let mut lines = golden.lines();
    let mut head = Fields(lines.next().unwrap().split_whitespace());
    assert_eq!(head.s(), "map");
    assert_eq!(checksum, head.i(), "checksum");
    assert_eq!(cm.num_inline_models() as i32, head.i(), "inline models");
    assert_eq!(cm.num_clusters(), head.i(), "clusters");

    let mut mismatches = 0;
    for (n, line) in lines.enumerate() {
        let (_, expected) = line.split_once(" | ").unwrap();
        let mut f = Fields(line.split_whitespace());
        let got = match f.s() {
            "T" => {
                let (s, e, mins, maxs) = (f.v(), f.v(), f.v(), f.v());
                let (model, mask) = (f.i(), f.i());
                f.bar();
                fmt_trace(&cm.box_trace(s, e, mins, maxs, model, mask, false).unwrap())
            }
            "R" => {
                let (s, e, mins, maxs) = (f.v(), f.v(), f.v(), f.v());
                let (model, mask) = (f.i(), f.i());
                let (origin, angles) = (f.v(), f.v());
                f.bar();
                fmt_trace(&cm.transformed_box_trace(s, e, mins, maxs, model, mask, origin, angles, false).unwrap())
            }
            "P" => {
                let p = f.v();
                let leaf = cm.point_leafnum(p);
                format!(
                    "{} {} {} {}",
                    cm.point_contents(p, 0).unwrap(),
                    leaf,
                    cm.leaf_cluster(leaf).unwrap(),
                    cm.leaf_area(leaf).unwrap()
                )
            }
            k => panic!("bad kind {k}"),
        };
        if got != expected {
            mismatches += 1;
            if mismatches <= 5 {
                eprintln!("{map} line {}: {line}\n   got: {got}", n + 2);
            }
        }
    }
    assert_eq!(mismatches, 0, "{map}: {mismatches} mismatches");
}

macro_rules! golden {
    ($($name:ident),*) => {$(
        #[test]
        fn $name() {
            run_golden(stringify!($name), include_str!(concat!("golden/", stringify!($name), ".golden")));
        }
    )*};
}

golden!(q3dm1, q3dm6, q3dm17, q3tourney2, q3ctf1);

#[test]
fn temp_box_and_areas() {
    let Some((mut cm, _)) = load("maps/q3dm17.bsp") else { return };
    // a box model hit from the side
    let h = cm.temp_box_model(Vec3::new(-16.0, -16.0, -24.0), Vec3::new(16.0, 16.0, 32.0), false);
    assert_eq!(h, BOX_MODEL_HANDLE);
    let t = cm
        .transformed_box_trace(
            Vec3::new(-100.0, 0.0, 0.0),
            Vec3::new(100.0, 0.0, 0.0),
            Vec3::ZERO,
            Vec3::ZERO,
            h,
            MASK_SHOT,
            Vec3::new(10.0, 0.0, 0.0),
            Vec3::ZERO,
            false,
        )
        .unwrap();
    assert_eq!(t.contents, CONTENTS_BODY);
    assert_eq!(t.plane.normal, Vec3::new(-1.0, 0.0, 0.0));
    assert!((t.endpos[0] - (10.0 - 16.0 - 0.125)).abs() < 0.01, "{:?}", t.endpos);

    // every area is connected to itself, and area bits cover all areas
    for a in 0..cm.num_areas() as i32 {
        assert!(cm.areas_connected(a, a).unwrap());
    }
    let mut bits = [0u8; q3_shared::MAX_MAP_AREA_BYTES];
    let n = cm.write_area_bits(&mut bits, 0);
    assert_eq!(n, cm.num_areas().div_ceil(8));
    assert_eq!(bits[0] & 1, 1);
}
