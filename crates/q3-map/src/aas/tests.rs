//! Differential tests use only locally installed maps and reference tools.
use super::*;
use q3_botlib::{
    aas::{AasWorld, TFL_DEFAULT},
    aasfile::TRAVELTYPE_MASK,
    libvar::LibVars,
};
use q3_common::fs::pk3::ZipArchive;
use std::{collections::BTreeMap, path::Path, process::Command, time::Instant};

fn counts(w: &AasWorld) -> [usize; 8] {
    [
        w.areas.len(),
        w.faces.len(),
        w.edges.len(),
        w.vertexes.len(),
        w.planes.len(),
        w.reachability.len(),
        w.clusters.len(),
        w.portals.len(),
    ]
}
fn types(w: &AasWorld) -> BTreeMap<i32, usize> {
    let mut out = BTreeMap::new();
    for r in &w.reachability {
        *out.entry(r.traveltype & TRAVELTYPE_MASK).or_default() += 1
    }
    out
}
fn load(path: &Path, imp: &mut backend::Imports, sum: i32) -> AasWorld {
    let mut w = AasWorld::default();
    assert_eq!(
        w.load_aas_file(imp, path.to_str().unwrap(), Some(sum)),
        0,
        "{}",
        path.display()
    );
    w.loaded = true;
    w.init_settings(&mut LibVars::default());
    w.init_routing(imp, &mut LibVars::default());
    w.initialized = true;
    w
}
fn routes(reference: &mut AasWorld, rust: &mut AasWorld) -> [usize; 4] {
    let mut seed = 0x9384b11du32;
    let candidates: Vec<_> = reference
        .areas
        .iter()
        .skip(1)
        .filter(|a| reference.areasettings[a.areanum as usize].numreachableareas > 0)
        .map(|a| a.center)
        .collect();
    let mut pick = || {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        candidates[(u64::from(seed) * candidates.len() as u64 >> 32) as usize]
    };
    let mut counts = [0; 4];
    for _ in 0..256 {
        let a = pick();
        let b = pick();
        let route = |w: &mut AasWorld| {
            let i = w.point_area_num(a);
            let j = w.point_area_num(b);
            if i == 0 || j == 0 {
                return 0;
            }
            w.area_travel_time_to_goal_area(i, Some(a), j, TFL_DEFAULT)
        };
        let ct = route(reference);
        let rt = route(rust);
        counts[0] += usize::from(ct > 0);
        counts[1] += usize::from(rt > 0);
        counts[2] += usize::from((ct > 0) == (rt > 0));
        counts[3] += usize::from(ct == rt)
    }
    counts
}
fn from_pak(paks: &[ZipArchive], name: &str) -> Option<Vec<u8>> {
    paks.iter()
        .rev()
        .find_map(|p| p.find(name).map(|e| p.read(e).unwrap()))
}
#[test]
fn bsp_to_aas_parity() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let tool = root.join("target/map-tools/bin/bspc");
    if !tool.is_file() {
        return;
    }
    let mut paths: Vec<_> = std::fs::read_dir(root.join("../Quake-III-Arena/build/baseq3"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension().is_some_and(|x| x == "pk3")
                && p.file_name().unwrap().to_string_lossy().starts_with("pak")
        })
        .collect();
    paths.sort();
    let paks: Vec<_> = paths.iter().map(|p| ZipArchive::open(p).unwrap()).collect();
    let work = std::env::temp_dir().join(format!(
        "bspc-parity-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    for name in [
        "rq3dm1",
        "rq3dm2",
        "q3dm17",
        "q3tourney2",
        "q3dm1",
        "q3dm6",
        "q3ctf1",
        "rq3dm3",
    ] {
        let bytes = if name.starts_with('r') {
            let path = root.join(format!("target/maps/quake3/baseq3/maps/{name}.bsp"));
            if !path.is_file() {
                continue;
            }
            std::fs::read(path).unwrap()
        } else {
            let Some(b) = from_pak(&paks, &format!("maps/{name}.bsp")) else {
                continue;
            };
            b
        };
        let dir = work.join(name);
        let out = dir.join("rust");
        std::fs::create_dir_all(&out).unwrap();
        let path = dir.join(format!("{name}.bsp"));
        std::fs::write(&path, &bytes).unwrap();
        let start = Instant::now();
        let reference = Command::new(&tool)
            .current_dir(&dir)
            .args([
                "-threads",
                "1",
                "-bsp2aas",
                path.to_str().unwrap(),
                "-noverbose",
            ])
            .output()
            .unwrap();
        let ct = start.elapsed();
        let start = Instant::now();
        main(&[
            "-threads".into(),
            "1".into(),
            "-noverbose".into(),
            "-output".into(),
            out.to_string_lossy().into_owned(),
            "-bsp2aas".into(),
            path.to_string_lossy().into_owned(),
        ])
        .unwrap();
        let rt = start.elapsed();
        let (mut imp, sum) = backend::Imports::load(&path, bytes, false).unwrap();
        let mut w = load(&out.join(format!("{name}.aas")), &mut imp, sum);
        eprintln!("BSPC {name} Rust {rt:.3?} {:?} {:?}", counts(&w), types(&w));
        let c = path.with_extension("aas");
        let mut refs = vec![];
        if reference.status.success() {
            refs.push(("C", c));
        } else {
            assert!(
                matches!(name, "q3dm1" | "q3dm6" | "q3ctf1")
                    && String::from_utf8_lossy(&reference.stdout).contains("Tried parent"),
                "C failed on {name}"
            );
            eprintln!("BSPC {name} C {ct:.3?} Tried parent");
        }
        if let Some(bytes) = from_pak(&paks, &format!("maps/{name}.aas")) {
            let path = dir.join("retail.aas");
            std::fs::write(&path, bytes).unwrap();
            refs.push(("retail", path));
        }
        for (kind, path) in refs {
            let mut other = load(&path, &mut imp, sum);
            if kind == "C" && name == "rq3dm1" {
                // Isolate the optimizer by feeding exactly the same geometry to both.
                let op = dir.join("optimized.aas");
                std::fs::copy(&path, &op).unwrap();
                let run = Command::new(&tool)
                    .current_dir(&dir)
                    .args(["-aasopt", "optimized.aas"])
                    .output()
                    .unwrap();
                assert!(run.status.success());
                let ref_opt = load(&op, &mut imp, sum);
                let mut rs_opt = AasWorld::default();
                assert_eq!(
                    rs_opt.load_aas_file(&mut imp, path.to_str().unwrap(), Some(sum)),
                    0
                );
                optimize::optimize(&mut rs_opt);
                assert_eq!(rs_opt.areas, ref_opt.areas);
                assert_eq!(rs_opt.vertexes, ref_opt.vertexes);
                assert_eq!(rs_opt.faces, ref_opt.faces);
                assert_eq!(rs_opt.edges, ref_opt.edges);
                assert_eq!(rs_opt.reachability, ref_opt.reachability);
            }
            if kind == "C" && name == "q3dm17" {
                // Isolate reachability from the BSP/area compiler. Recalculate a
                // clean nav graph on the C tool's unoptimized area geometry.
                let mut geometry = AasWorld::default();
                assert_eq!(
                    geometry.load_aas_file(&mut imp, path.to_str().unwrap(), Some(sum)),
                    0
                );
                for a in &mut geometry.areasettings {
                    a.numreachableareas = 0;
                    a.firstreachablearea = 0;
                    a.cluster = 0;
                    a.clusterareanum = 0;
                }
                backend::reach_and_clusters(&mut geometry, &mut imp, sum, &mut LibVars::default());
                eprintln!(
                    "BSPC {name} botlib-on-C {:?} {:?}",
                    counts(&geometry),
                    types(&geometry)
                );
                assert_eq!(
                    types(&geometry).get(&q3_botlib::aasfile::TRAVEL_JUMPPAD),
                    types(&other).get(&q3_botlib::aasfile::TRAVEL_JUMPPAD)
                );
                geometry.validate_aas_data().unwrap();
            }
            let cmp = routes(&mut other, &mut w);
            eprintln!(
                "BSPC {name} {kind} {ct:.3?} {:?} {:?} routes {:?}",
                counts(&other),
                types(&other),
                cmp
            );
            assert!(
                cmp[0] > 0 && cmp[1] > 0,
                "{name}: routing never found a path"
            );
            if kind == "C" {
                for (got, expected) in counts(&w).into_iter().zip(counts(&other)) {
                    assert!(
                        got.abs_diff(expected) * 100 <= expected * 2,
                        "{name}: {got} vs {expected}"
                    );
                }
                assert!(cmp[2] >= 240, "{name}: routing agreement {cmp:?}");
            }
            if kind == "C" && matches!(name, "rq3dm1" | "rq3dm2" | "rq3dm3" | "q3dm17") {
                assert!(
                    std::fs::read(out.join(format!("{name}.aas"))).unwrap()
                        == std::fs::read(&path).unwrap(),
                    "{name}: serialized AAS differs from C"
                );
                assert_eq!(types(&w), types(&other));
                assert_eq!(w.areas.len(), other.areas.len());
                assert_eq!(w.bboxes, other.bboxes);
                assert_eq!(w.planes, other.planes);
                assert_eq!(w.nodes, other.nodes);
                assert_eq!(w.areas, other.areas);
                assert_eq!(w.faces, other.faces);
                assert_eq!(w.faceindex, other.faceindex);
                assert_eq!(w.edges, other.edges);
                assert_eq!(w.edgeindex, other.edgeindex);
                assert_eq!(w.vertexes, other.vertexes);
                assert_eq!(w.clusters, other.clusters);
                assert_eq!(w.portals, other.portals);
                assert_eq!(cmp[3], 256);
                assert_eq!(cmp[2], 256);
            }
        }
    }
    if work.exists() {
        std::fs::remove_dir_all(work).unwrap()
    }
}
