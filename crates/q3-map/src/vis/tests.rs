use super::*;
use q3_common::{cm::ClipMap, cvar::Cvars};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

/// A private C-compiled BSP and PRT shared by both halves of a comparison.
pub(crate) struct Fixture {
    pub maps: PathBuf,
    root: PathBuf,
    tool: PathBuf,
}
impl Fixture {
    pub(crate) fn new(map: &str, tag: &str) -> Option<Self> {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let tool = std::env::var_os("Q3MAP_C_BIN")
            .map(PathBuf::from)
            .unwrap_or_else(|| repo.join("target/map-tools/bin/q3map"))
            .canonicalize()
            .ok()?;
        let data = std::env::var_os("Q3MAP_GAMEDIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| repo.join("target/maps/quake3/baseq3"))
            .canonicalize()
            .ok()?;
        let src = data.join("maps").join(format!("{map}.map"));
        if !tool.is_file()
            || !src.is_file()
            || !data.join("scripts/shaderlist.txt").is_file()
            || !data.join("textures").is_dir()
        {
            return None;
        }
        let root = std::env::temp_dir().join(format!(
            "q3map-{tag}-{map}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let base = root.join("quake3/baseq3");
        let maps = base.join("maps");
        std::fs::create_dir_all(&maps).unwrap();
        for name in ["textures", "scripts", "env", "models"] {
            if data.join(name).exists() {
                std::os::unix::fs::symlink(data.join(name), base.join(name)).unwrap()
            }
        }
        std::fs::copy(src, maps.join("input.map")).unwrap();
        let f = Self { maps, root, tool };
        f.c(&[], "input.map");
        Some(f)
    }
    pub(crate) fn copy(&self, src: &str, dst: &str) {
        std::fs::copy(self.maps.join(src), self.maps.join(dst)).unwrap();
    }
    pub(crate) fn c(&self, flags: &[&str], name: &str) {
        let now = Instant::now();
        let out = Command::new(&self.tool)
            .args(flags)
            .arg(name)
            .current_dir(&self.maps)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{} {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        eprintln!("C {flags:?} {name} {:.3}s", now.elapsed().as_secs_f64());
    }
    pub(crate) fn rust(&self, main: fn(&[String]) -> Result<()>, flags: &[&str], name: &str) {
        let mut args: Vec<_> = flags.iter().map(|s| s.to_string()).collect();
        args.push(self.maps.join(name).to_string_lossy().into_owned());
        let now = Instant::now();
        main(&args).unwrap();
        eprintln!("Rust {flags:?} {name} {:.3}s", now.elapsed().as_secs_f64());
    }
    pub(crate) fn read(&self, name: &str) -> BspFile {
        BspFile::load_file(self.maps.join(name)).unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
#[cfg(unix)]
fn generated_map_pvs_matches_c() {
    for map in ["rq3dm1", "rq3dm2", "rq3dm3"] {
        let Some(f) = Fixture::new(map, "vis") else {
            continue;
        };
        let mut modes = vec![vec!["-fast"], vec![]];
        if map == "rq3dm1" {
            modes.extend([
                vec!["-merge"],
                vec!["-nopassage"],
                vec!["-passageOnly"],
                vec!["-nosort"],
            ]);
        }
        for mode in modes {
            for dst in ["c", "rust"] {
                for ext in ["prt", "bsp"] {
                    f.copy(&format!("input.{ext}"), &format!("{dst}.{ext}"))
                }
            }
            let mut cflags = vec!["-vis", "-threads", "1"];
            cflags.extend(&mode);
            f.c(&cflags, "c.bsp");
            if mode.is_empty() {
                let reference = std::fs::read(f.maps.join("c.bsp")).unwrap();
                // The thread sweep runs on the small maps; rq3dm3 takes
                // minutes per debug-build pass, so it checks all cores once.
                let (sweep, runs): (&[&str], _) = if map == "rq3dm3" {
                    (&["12"], 1)
                } else {
                    (&["1", "2", "4", "8", "12"], 2)
                };
                for &threads in sweep {
                    for run in 1..=runs {
                        f.copy("input.bsp", "rust.bsp");
                        f.rust(main, &["-threads", threads, "-saveprt"], "rust.bsp");
                        let actual = std::fs::read(f.maps.join("rust.bsp")).unwrap();
                        assert!(reference == actual, "{map}, {threads} threads, run {run}");
                    }
                }
            } else {
                f.rust(main, &mode, "rust.bsp");
            }
            let c = f.read("c.bsp");
            let r = f.read("rust.bsp");
            assert!(c.visibility == r.visibility, "{map} {mode:?} PVS mismatch");
            let clips = [c, r].map(|b| {
                let mut cm = ClipMap::new(&mut Cvars::new());
                cm.load_map("maps/test.bsp", false, |_| Some(b.write()))
                    .unwrap();
                cm
            });
            let clusters = clips[0].num_clusters() as usize;
            let mut rng = 3217u32;
            let mut random = || {
                rng = rng.wrapping_mul(1664525).wrapping_add(1013904223);
                (rng >> 8) as usize % clusters
            };
            for _ in 0..8192 {
                let (a, b) = (random(), random());
                let visible = |cm: &ClipMap| cm.cluster_pvs(a as i32)[b / 8] & (1 << (b % 8)) != 0;
                assert_eq!(visible(&clips[0]), visible(&clips[1]))
            }
        }
    }
}
