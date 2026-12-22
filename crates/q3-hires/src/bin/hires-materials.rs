//! `hires-materials`: a pack of material maps (`<stem>_orm.tga`) for the
//! retail textures (see `tools/upscale/README.md`).
//!
//! ```text
//! hires-materials --base <dir with pak*.pk3> [--pak <other.pk3> ...] --out <zz_materials.pk3>
//!                 [--only <text>] [--dump <dir>]
//! hires-materials --base <dir with pak*.pk3> --list [--only <text>]
//! ```
//!
//! `--list` prints each image's kind (metal or not, base roughness)
//! instead of making the pack.
//!
//! Every world texture and model skin that [`q3_hires::materials::classify`]
//! knows gets an ORM map at its own size, made by
//! [`q3_hires::materials::orm_map`] from the retail colours. The renderers
//! enlarge it to a hires texture's size when they load it.

use std::path::PathBuf;

use q3_common::fs::pk3::ZipArchive;
use q3_hires::materials::{classify, is_light, orm_map};
use q3_hires::{pack, tga24, wraps};
use q3_renderer::tr_image::material_map_names;

fn usage() -> ! {
    eprintln!("usage: hires-materials --base <dir with pak*.pk3> [--pak <pk3> ...] (--out <pk3> | --list) [--only <text>] [--dump <dir>]");
    std::process::exit(2)
}

fn main() -> std::io::Result<()> {
    let (mut paks, mut out, mut only, mut dump, mut list) = (Vec::<PathBuf>::new(), None, String::new(), None, false);
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        if k == "--list" {
            list = true;
            continue;
        }
        let v = it.next().unwrap_or_else(|| usage());
        match k.as_str() {
            "--base" => paks.extend(pack::retail_paks(v.as_ref())?),
            "--pak" => paks.push(v.into()),
            "--out" => out = Some(PathBuf::from(v)),
            "--only" => only = v.to_ascii_lowercase(),
            "--dump" => dump = Some(PathBuf::from(v)),
            _ => usage(),
        }
    }
    if paks.is_empty() || (out.is_none() && !list) {
        usage()
    }
    let paks: Vec<ZipArchive> = paks.iter().map(|p| ZipArchive::open(p)).collect::<Result<_, _>>()?;
    let jobs = pack::jobs(&paks, |n| classify(n).is_some() && n.contains(&only), |n| material_map_names(n)[1].clone());
    if list {
        for job in &jobs {
            if let Some(k) = classify(&job.name) {
                println!("{} {:.2} {}", if k.metal { "metal" } else { "-" }, k.roughness, job.name);
            }
        }
        return Ok(());
    }
    let out = out.expect("checked above");
    println!("{} material maps", jobs.len());
    let n = pack::build(&paks, &jobs, &out, dump.as_deref(), |job, pic| {
        let (w, h) = (pic.width as usize, pic.height as usize);
        let kind = classify(&job.name)?;
        (w >= 8 && h >= 8).then(|| tga24(&orm_map(&pic.data, w, h, kind, wraps(&job.name), !is_light(&job.name)), w, h))
    })?;
    println!("wrote {} ({n} maps, {} MiB)", out.display(), std::fs::metadata(&out)?.len() >> 20);
    Ok(())
}
