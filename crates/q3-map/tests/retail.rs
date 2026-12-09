//! Round trips on the retail data in `../Quake-III-Arena/build/baseq3`.
//! Every test skips silently when the paks are absent.

use std::path::PathBuf;

use q3_common::fs::pk3::ZipArchive;
use q3_map::bspfile::{self, BspFile, HEADER_LUMPS, WRITE_ORDER};
use q3_map::imagelib;

fn paks() -> Vec<ZipArchive> {
    let base = std::env::var_os("Q3_BASEQ3")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../Quake-III-Arena/build/baseq3")
        });
    (0..9)
        .filter_map(|i| ZipArchive::open(&base.join(format!("pak{i}.pk3"))).ok())
        .collect()
}

/// Every retail .bsp: load, write, compare.
///
/// 36 of the 37 retail maps come back byte-identical, so they must. The
/// exception is q3dm6.bsp, written by an older q3map that put the
/// draw indexes lump before the fogs lump (the released `WriteBSPFile`
/// writes fogs, then draw indexes). Files whose lumps are not in
/// [`WRITE_ORDER`] are compared lump by lump: identical lengths and
/// contents.
#[test]
fn retail_bsp_round_trip() {
    let mut maps = 0;
    let mut identical = 0;
    for pak in paks() {
        for e in pak.entries().iter().filter(|e| e.name.ends_with(".bsp")) {
            let bytes = pak.read(e).unwrap();
            let bsp = BspFile::load(&bytes).unwrap_or_else(|err| panic!("{}: {err}", e.name));
            let out = bsp.write();
            maps += 1;
            if out == bytes {
                identical += 1;
                continue;
            }
            let lumps_in = bspfile::read_header(&bytes).unwrap();
            let lumps_out = bspfile::read_header(&out).unwrap();
            for l in 0..HEADER_LUMPS {
                let (oi, li) = lumps_in[l];
                let (oo, lo) = lumps_out[l];
                assert_eq!(li, lo, "{}: lump {l} length", e.name);
                assert_eq!(
                    &bytes[oi as usize..(oi + li) as usize],
                    &out[oo as usize..(oo + lo) as usize],
                    "{}: lump {l} contents",
                    e.name
                );
            }
            // a reloaded copy is the same data
            assert_eq!(BspFile::load(&out).unwrap(), bsp, "{}", e.name);
            let order: Vec<usize> = {
                let mut v: Vec<usize> = (0..HEADER_LUMPS).collect();
                v.sort_by_key(|&l| lumps_in[l].0);
                v
            };
            assert_ne!(
                order, WRITE_ORDER,
                "{}: same lump order but different bytes",
                e.name
            );
        }
    }
    if maps > 0 {
        eprintln!("{maps} retail maps, {identical} byte-identical after load/write");
    }
}

/// Retail entity strings: parse, unparse, parse again. Each unparse
/// reverses the key order of every entity (C prepends parsed pairs), so
/// the second parse has every entity's pairs reversed, and a second
/// unparse restores the first parse's order.
#[test]
fn retail_entities_round_trip() {
    for pak in paks() {
        for e in pak.entries().iter().filter(|e| e.name.ends_with(".bsp")) {
            let bsp = BspFile::load(&pak.read(e).unwrap()).unwrap();
            let ents = bsp
                .parse_entities()
                .unwrap_or_else(|err| panic!("{}: {err}", e.name));
            assert!(!ents.is_empty());
            assert_eq!(
                ents[0].value_for_key("classname"),
                "worldspawn",
                "{}",
                e.name
            );
            let once = bspfile::unparse_entities(&ents).unwrap();
            let ents2 = bspfile::parse_entities(&once).unwrap();
            assert_eq!(ents.len(), ents2.len());
            for (a, b) in ents.iter().zip(&ents2) {
                let rev: Vec<_> = a.epairs.iter().rev().cloned().collect();
                assert_eq!(rev, b.epairs, "{}", e.name);
            }
            let twice = bspfile::unparse_entities(&ents2).unwrap();
            let ents3 = bspfile::parse_entities(&twice).unwrap();
            assert_eq!(ents3, ents, "{}", e.name);
            assert_eq!(bspfile::unparse_entities(&ents3).unwrap(), once);
        }
    }
}

/// A retail JPEG and a retail TGA decode to plausible images.
#[test]
fn retail_images() {
    let paks = paks();
    let find = |suffix: &str| {
        paks.iter().find_map(|p| {
            p.entries()
                .iter()
                .find(|e| e.name.starts_with("textures/") && e.name.ends_with(suffix))
                .map(|e| p.read(e).unwrap())
        })
    };
    if let Some(jpg) = find(".jpg") {
        let img = imagelib::load_jpg_buffer(&jpg).unwrap();
        assert!(img.width > 0 && img.height > 0);
        assert_eq!(img.pixels.len(), img.width * img.height * 4);
        assert!(img.pixels.chunks(4).all(|p| p[3] == 255));
        assert_eq!(imagelib::load_image_buffer(&jpg).unwrap(), img);
    }
    if let Some(tga) = find(".tga") {
        let img = imagelib::load_tga_buffer(&tga).unwrap();
        assert!(img.width > 0 && img.height > 0);
        assert_eq!(img.pixels.len(), img.width * img.height * 4);
    }
}
