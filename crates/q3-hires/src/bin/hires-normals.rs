//! `hires-normals`: a pack of normal maps for the textures of other packs
//! (see `tools/upscale/README.md`).
//!
//! ```text
//! hires-normals --pak <zz_hires.pk3> [--pak ...] --out <zz_hires_n.pk3>
//!               [--scale 4] [--strength 1] [--shrink 2] [--only <text>] [--dump <dir>]
//! ```
//!
//! Every world texture and model skin of the paks (the last pak that has
//! a name wins, as in the game) gets `<stem>_n.tga`, made by
//! [`q3_hires::normal_map`], stored in the output pack. `--scale` is how
//! many times larger the images are than the retail ones (upscale.py's
//! `--scale`). `--shrink` stores each map that many times smaller each
//! way ([`q3_hires::shrink_normals`]; the renderers enlarge it bilinearly
//! at load): 2, the default, makes the pack a quarter of the size, 1
//! keeps the full size. `--dump` also writes each map there as a file.

use std::path::PathBuf;

use q3_common::fs::pk3::ZipArchive;
use q3_hires::{Params, normal_map, normal_name, pack, shrink_normals, tga24, wants_normals, wraps};

fn usage() -> ! {
    eprintln!("usage: hires-normals --pak <pk3> [--pak ...] --out <pk3> [--scale 4] [--strength 1] [--shrink 2] [--only <text>] [--dump <dir>]");
    std::process::exit(2)
}

fn main() -> std::io::Result<()> {
    let (mut paks, mut out, mut scale, mut strength, mut only, mut dump) = (Vec::<PathBuf>::new(), None, 4.0f32, 1.0f32, String::new(), None);
    let mut shrink = 2usize;
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        let v = it.next().unwrap_or_else(|| usage());
        match k.as_str() {
            "--pak" => paks.push(v.into()),
            "--out" => out = Some(PathBuf::from(v)),
            "--scale" => scale = v.parse().unwrap_or_else(|_| usage()),
            "--strength" => strength = v.parse().unwrap_or_else(|_| usage()),
            "--shrink" => shrink = v.parse().unwrap_or_else(|_| usage()),
            "--only" => only = v.to_ascii_lowercase(),
            "--dump" => dump = Some(PathBuf::from(v)),
            _ => usage(),
        }
    }
    let Some(out) = out.filter(|_| !paks.is_empty()) else { usage() };
    let paks: Vec<ZipArchive> = paks.iter().map(|p| ZipArchive::open(p)).collect::<Result<_, _>>()?;
    let jobs = pack::jobs(&paks, |n| wants_normals(n) && n.contains(&only), normal_name);
    println!("{} normal maps", jobs.len());
    let n = pack::build(&paks, &jobs, &out, dump.as_deref(), |job, pic| {
        let (w, h) = (pic.width as usize, pic.height as usize);
        (w >= 8 && h >= 8).then(|| {
            let full = normal_map(&pic.data, w, h, &Params { scale, strength, wrap: wraps(&job.name) });
            // never smaller than the retail image
            let f = if shrink as f32 <= scale { shrink } else { 1 };
            let (n, sw, sh) = shrink_normals(&full, w, h, f);
            tga24(&n, sw, sh)
        })
    })?;
    println!("wrote {} ({n} maps, {} MiB)", out.display(), std::fs::metadata(&out)?.len() >> 20);
    Ok(())
}
