//! `hires-check`: how far each image of a hires pack strays from the
//! retail image it replaces (see `tools/upscale/README.md`).
//!
//! ```text
//! hires-check --base <dir with pak*.pk3> --pak <zz_hires.pk3> [--only <text>] [--dump <dir>] > report.csv
//! ```
//!
//! Each image of the pack is box-filtered back to the retail size
//! ([`q3_hires::check::compare`]) and compared: the colour and alpha
//! errors, the shift of the mean luminance, and how much of the image
//! passes an alpha test (`GE128`) before and after. One CSV line an image, the worst first. `--dump`
//! also writes each pair as a TGA there ([`q3_hires::check::pair`]).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use q3_common::fs::pk3::{ZipArchive, ZipEntry};
use q3_hires::check::{Diff, compare};

fn usage() -> ! {
    eprintln!("usage: hires-check --base <dir with pak*.pk3> --pak <pk3> [--only <text>] [--dump <dir>]");
    std::process::exit(2)
}

fn main() -> std::io::Result<()> {
    let (mut base, mut pak, mut only, mut dump) = (None, None, String::new(), None);
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        let v = it.next().unwrap_or_else(|| usage());
        match k.as_str() {
            "--base" => base = Some(PathBuf::from(v)),
            "--pak" => pak = Some(PathBuf::from(v)),
            "--only" => only = v.to_ascii_lowercase(),
            "--dump" => dump = Some(PathBuf::from(v)),
            _ => usage(),
        }
    }
    let (Some(base), Some(pak)) = (base, pak) else { usage() };

    // the retail images, later paks winning as in the game
    let names = q3_hires::pack::retail_paks(&base)?;
    let retail: Vec<ZipArchive> = names.iter().map(|p| ZipArchive::open(p)).collect::<Result<_, _>>()?;
    let mut original: HashMap<String, (usize, ZipEntry)> = HashMap::new();
    for (i, a) in retail.iter().enumerate() {
        for e in a.entries() {
            original.insert(e.name.clone(), (i, e.clone()));
        }
    }
    let hires = ZipArchive::open(&pak)?;
    let jobs: Vec<&ZipEntry> = hires.entries().iter().filter(|e| e.name.contains(&only) && original.contains_key(&e.name)).collect();

    let rows = Mutex::new(Vec::<(String, Diff)>::new());
    let next = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()) {
            s.spawn(|| {
                while let Some(e) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let (i, ref o) = original[&e.name];
                    let (Ok(a), Ok(b)) = (retail[i].read(o), hires.read(e)) else { continue };
                    let (Some(a), Some(b)) = (q3_hires::pack::decode(&e.name, &a), q3_hires::pack::decode(&e.name, &b)) else { continue };
                    if let Some(dir) = &dump {
                        let (w, h, rgb) = q3_hires::check::pair(&a.data, a.width as usize, a.height as usize, &b.data, b.width as usize, b.height as usize);
                        let _ = std::fs::create_dir_all(dir);
                        let _ = std::fs::write(dir.join(e.name.replace('/', "__")), q3_hires::tga24(&rgb, w, h));
                    }
                    if let Some(d) = compare(&a.data, a.width as usize, a.height as usize, &b.data, b.width as usize, b.height as usize) {
                        rows.lock().unwrap().push((e.name.clone(), d));
                    } else {
                        eprintln!("{}: {}x{} is not a multiple of {}x{}", e.name, b.width, b.height, a.width, a.height);
                    }
                }
            });
        }
    });
    let mut rows = rows.into_inner().unwrap();
    rows.sort_by(|a, b| b.1.score().total_cmp(&a.1.score()));
    println!("name,width,height,colour_error,alpha_error,brightness_shift,alpha_tested_before,alpha_tested_after");
    for (name, d) in rows {
        println!(
            "{name},{},{},{:.4},{:.4},{:.4},{:.4},{:.4}",
            d.width, d.height, d.colour, d.alpha, d.brightness, d.coverage_before, d.coverage_after
        );
    }
    Ok(())
}
