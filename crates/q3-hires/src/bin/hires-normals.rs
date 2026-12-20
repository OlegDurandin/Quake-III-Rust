//! `hires-normals`: a pack of normal maps for the textures of other packs
//! (see `tools/upscale/README.md`).
//!
//! ```text
//! hires-normals --pak <zz_hires.pk3> [--pak ...] --out <zz_hires_n.pk3>
//!               [--scale 4] [--strength 1] [--only <text>] [--dump <dir>]
//! ```
//!
//! Every world texture and model skin of the paks (the last pak that has
//! a name wins, as in the game) gets `<stem>_n.tga`, made by
//! [`q3_hires::normal_map`], stored in the output pack. `--scale` is how
//! many times larger the images are than the retail ones (upscale.py's
//! `--scale`); `--dump` also writes each map there as a file.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use q3_common::fs::pk3::ZipArchive;
use q3_hires::{Params, normal_map, normal_name, tga24, wants_normals, wraps, zip::StoredZip};
use q3_renderer::tr_image::RawImage;

struct Args {
    paks: Vec<PathBuf>,
    out: PathBuf,
    scale: f32,
    strength: f32,
    only: String,
    dump: Option<PathBuf>,
}

fn usage() -> ! {
    eprintln!("usage: hires-normals --pak <pk3> [--pak ...] --out <pk3> [--scale 4] [--strength 1] [--only <text>] [--dump <dir>]");
    std::process::exit(2)
}

fn args() -> Args {
    let mut a = Args { paks: Vec::new(), out: PathBuf::new(), scale: 4.0, strength: 1.0, only: String::new(), dump: None };
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        let v = it.next().unwrap_or_else(|| usage());
        match k.as_str() {
            "--pak" => a.paks.push(v.into()),
            "--out" => a.out = v.into(),
            "--scale" => a.scale = v.parse().unwrap_or_else(|_| usage()),
            "--strength" => a.strength = v.parse().unwrap_or_else(|_| usage()),
            "--only" => a.only = v.to_ascii_lowercase(),
            "--dump" => a.dump = Some(v.into()),
            _ => usage(),
        }
    }
    if a.paks.is_empty() || a.out.as_os_str().is_empty() {
        usage()
    }
    a
}

fn decode(name: &str, data: &[u8]) -> Option<RawImage> {
    let r = if name.ends_with(".jpg") {
        q3_renderer::tr_image_jpg::load_jpg(name, data)
    } else {
        q3_renderer::tr_image_tga::load_tga(name, data)
    };
    r.map_err(|e| eprintln!("{name}: {e:?}")).ok()
}

fn main() -> std::io::Result<()> {
    let a = args();
    let paks: Vec<ZipArchive> = a.paks.iter().map(|p| ZipArchive::open(p)).collect::<Result<_, _>>()?;

    // normal map name -> (pak, image name, entry): a .tga wins over a
    // .jpg of the same stem, as the game looks for the .tga in every pak
    // first; else the later pak wins
    let mut jobs: BTreeMap<String, (usize, String, _)> = BTreeMap::new();
    for (i, pak) in paks.iter().enumerate() {
        for e in pak.entries() {
            if wants_normals(&e.name) && e.name.contains(&a.only) {
                let n = normal_name(&e.name);
                let tga = e.name.ends_with(".tga");
                if !jobs.get(&n).is_some_and(|old| old.1.ends_with(".tga") && !tga) {
                    jobs.insert(n, (i, e.name.clone(), e.clone()));
                }
            }
        }
    }
    let jobs: Vec<_> = jobs.into_iter().collect();
    println!("{} normal maps", jobs.len());

    let tmp = a.out.with_extension("pk3.tmp");
    let zip = Mutex::new(StoredZip::new(std::io::BufWriter::with_capacity(1 << 22, std::fs::File::create(&tmp)?)));
    let next = AtomicUsize::new(0);
    let done = AtomicUsize::new(0);
    let failed = Mutex::new(None);
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some((out_name, (pak, name, entry))) = jobs.get(i) else { break };
                    let Ok(data) = paks[*pak].read(entry) else {
                        eprintln!("{name}: unreadable");
                        continue;
                    };
                    let Some(pic) = decode(name, &data) else { continue };
                    let (w, h) = (pic.width as usize, pic.height as usize);
                    if w < 8 || h < 8 {
                        continue;
                    }
                    let p = Params { scale: a.scale, strength: a.strength, wrap: wraps(name) };
                    let file = tga24(&normal_map(&pic.data, w, h, &p), w, h);
                    if let Some(dir) = &a.dump {
                        let path = dir.join(out_name);
                        let _ = std::fs::create_dir_all(path.parent().unwrap_or(dir));
                        let _ = std::fs::write(path, &file);
                    }
                    if let Err(e) = zip.lock().unwrap().add(out_name, &file) {
                        *failed.lock().unwrap() = Some(e);
                        break;
                    }
                    let d = done.fetch_add(1, Ordering::Relaxed) + 1;
                    if d.is_multiple_of(200) {
                        println!("{d}/{}", jobs.len());
                    }
                }
            });
        }
    });
    if let Some(e) = failed.into_inner().unwrap() {
        return Err(e);
    }
    zip.into_inner().unwrap().finish()?;
    std::fs::rename(&tmp, &a.out)?;
    println!("wrote {} ({} maps, {} MiB)", a.out.display(), done.into_inner(), std::fs::metadata(&a.out)?.len() >> 20);
    Ok(())
}
