use super::*;
use crate::vis::tests::Fixture;

#[test]
fn generated_map_lighting_matches_c() {
    for map in ["rq3dm1", "rq3dm2", "rq3dm3"] {
        let Some(f) = Fixture::new(map, "light") else {
            continue;
        };
        f.c(&["-vis"], "input.bsp");
        let mut modes: Vec<&[&str]> = vec![&[], &["-extra"]];
        if map == "rq3dm1" {
            modes.extend([
                &["-extrawide", "-border", "-samplesize", "8"][..],
                &[
                    "-notrace",
                    "-nogrid",
                    "-novertex",
                    "-nosurf",
                    "-area",
                    "0.5",
                    "-point",
                    "2",
                ],
                &["-patchshadows"],
            ]);
        }
        for flags in modes {
            let mut cflags = vec!["-light"];
            cflags.extend(flags);
            f.copy("input.bsp", "c.bsp");
            f.copy("input.bsp", "rust.bsp");
            f.c(&cflags, "c.bsp");
            f.rust(main, flags, "rust.bsp");
            let c = f.read("c.bsp");
            let r = f.read("rust.bsp");
            assert_eq!(c.lightmaps.len(), r.lightmaps.len());
            for (i, (a, b)) in c
                .lightmaps
                .chunks_exact(128 * 128 * 3)
                .zip(r.lightmaps.chunks_exact(128 * 128 * 3))
                .enumerate()
            {
                let mut max = 0;
                let mut sum = 0;
                let mut within = 0;
                for (a, b) in a.chunks_exact(3).zip(b.chunks_exact(3)) {
                    let d = [0, 1, 2].map(|k| a[k].abs_diff(b[k]));
                    max = max.max(*d.iter().max().unwrap());
                    sum += d.iter().map(|&v| u32::from(v)).sum::<u32>();
                    within += u32::from(d.iter().all(|&v| v <= 2))
                }
                eprintln!(
                    "{map} {flags:?} atlas {i}: mean {:.8}, max {max}, {:.5}% within 2",
                    sum as f64 / (128. * 128. * 3.),
                    within as f64 * 100. / 16384.
                );
                assert_eq!(within, 16384);
                assert_eq!(max, 0, "{map} {flags:?} atlas {i}");
            }
            assert_eq!(c.draw_verts.len(), r.draw_verts.len());
            for (a, b) in c.draw_verts.iter().zip(&r.draw_verts) {
                assert_eq!(a.color, b.color, "{map} {flags:?} vertex");
            }
            assert_eq!(c.light_grid.len(), r.light_grid.len());
            assert!(
                c.light_grid.iter().zip(&r.light_grid).all(|(a, b)| a == b),
                "{map} grid"
            );
        }
    }
}

/// Exercise a curved lightmap and a targeted spotlight on the rq3dm1 fixture.
#[test]
fn curved_patch_under_spotlight() {
    let Some(f) = Fixture::new("rq3dm1", "patch") else {
        return;
    };
    let map = std::fs::read_to_string(f.maps.join("input.map")).unwrap();
    let first_brush = map.find("\n{\n(").unwrap();
    let patch = r#"
{
patchDef2
{
gothic_floor/largerblock3b
( 3 3 0 0 0 )
(
( ( -580 -580 128 0 0 ) ( -580 -480 144 0 0.5 ) ( -580 -380 128 0 1 ) )
( ( -480 -580 144 0.5 0 ) ( -480 -480 320 0.5 0.5 ) ( -480 -380 144 0.5 1 ) )
( ( -380 -580 128 1 0 ) ( -380 -480 144 1 0.5 ) ( -380 -380 128 1 1 ) )
)
}
}"#;
    let spot = r#"
{
"classname" "light"
"origin" "-475 -475 425"
"target" "patchlight"
"light" "500"
"radius" "80"
}
{
"classname" "target_position"
"origin" "-475 -475 144"
"targetname" "patchlight"
}
"#;
    let source = [&map[..first_brush], patch, &map[first_brush..], spot].concat();
    std::fs::write(f.maps.join("curve.map"), source).unwrap();
    f.c(&[], "curve.map");
    f.c(&["-vis"], "curve.bsp");
    assert!(
        f.read("curve.bsp")
            .surfaces
            .iter()
            .any(|s| s.surface_type == MST_PATCH && s.lightmap_num >= 0)
    );
    for flags in [&[][..], &["-extra"], &["-patchshadows"]] {
        f.copy("curve.bsp", "c.bsp");
        f.copy("curve.bsp", "rust.bsp");
        let mut cflags = vec!["-light"];
        cflags.extend(flags);
        f.c(&cflags, "c.bsp");
        f.rust(main, flags, "rust.bsp");
        let c = f.read("c.bsp");
        let r = f.read("rust.bsp");
        assert!(c.lightmaps == r.lightmaps, "patch atlas {flags:?}");
        // C leaves tw.patchshadows uninitialized for vertex and grid traces.
        // Compare these in default mode; avoid pinning an arbitrary C stack value.
        if flags.is_empty() {
            assert!(
                c.draw_verts
                    .iter()
                    .zip(&r.draw_verts)
                    .all(|(a, b)| a.color == b.color)
            );
            assert!(c.light_grid == r.light_grid);
        }
    }
}

#[test]
fn dirt_directions_cover_the_hemisphere_cosine_weighted() {
    let dirs = dirt::directions();
    let mut mean_z = 0.;
    for [x, y, z] in dirs {
        assert!((x * x + y * y + z * z - 1.).abs() < 1e-5);
        assert!(z > 0.);
        mean_z += z / dirt::RAYS as f32;
    }
    // E[cos] over a cosine-weighted hemisphere is 2/3
    assert!((mean_z - 2. / 3.).abs() < 0.02, "{mean_z}");
}

#[test]
fn dirt_value_from_hits() {
    let o = dirt::DirtOptions::default();
    assert_eq!(dirt::dirt_value([None; 8], &o), 1.);
    assert_eq!(dirt::dirt_value([Some(0.); 8], &o), 0.);
    // half the rays hit at half the depth: occlusion 0.25
    let hits = [Some(64.), None, Some(64.), None];
    assert!((dirt::dirt_value(hits, &o) - 0.75).abs() < 1e-6);
    let strong = dirt::DirtOptions { gain: 2., ..o };
    assert!((dirt::dirt_value(hits, &strong) - 0.5625).abs() < 1e-6);
    // a hit beyond the depth does not occlude
    assert_eq!(dirt::dirt_value([Some(500.)], &o), 1.);
    assert_eq!(dirt::dirt_value(std::iter::empty(), &o), 1.);
}

#[test]
fn dirt_spin_is_stable_and_spread() {
    assert_eq!(dirt::spin(3, 4, 5), dirt::spin(3, 4, 5));
    let a: Vec<f32> = (0..64).map(|x| dirt::spin(0, x, 0)).collect();
    assert!(a.iter().all(|v| (0. ..std::f32::consts::TAU).contains(v)));
    let mean = a.iter().sum::<f32>() / a.len() as f32;
    assert!((mean - std::f32::consts::PI).abs() < 0.6, "{mean}");
}
