//! `hires-match`: a hires pack with the colours of each image brought
//! back to the retail image's ([`q3_hires::matching::back_project`];
//! see `tools/upscale/README.md`).
//!
//! ```text
//! hires-match --base <dir with pak*.pk3> --pak <zz_hires.pk3> --out <new.pk3>
//! ```
//!
//! Every image of the pack that has a retail original is corrected and
//! written in its own format (a JPEG at quality 95, a TGA with or
//! without alpha as it was); every other file is copied as it is.

use std::collections::HashMap;
use std::path::PathBuf;

use q3_common::fs::pk3::{ZipArchive, ZipEntry};
use q3_hires::matching::back_project;
use q3_hires::{pack, tga24, tga32, wraps};

fn usage() -> ! {
    eprintln!("usage: hires-match --base <dir with pak*.pk3> --pak <pk3> --out <pk3>");
    std::process::exit(2)
}

fn jpeg(rgba: &[u8], w: usize, h: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let enc = jpeg_encoder::Encoder::new(&mut out, 95);
    enc.encode(rgba, w as u16, h as u16, jpeg_encoder::ColorType::Rgba).map_err(|e| eprintln!("jpeg: {e}")).ok()?;
    Some(out)
}

fn main() -> std::io::Result<()> {
    let (mut base, mut pak, mut out) = (None, None, None);
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        let v = it.next().unwrap_or_else(|| usage());
        match k.as_str() {
            "--base" => base = Some(PathBuf::from(v)),
            "--pak" => pak = Some(PathBuf::from(v)),
            "--out" => out = Some(PathBuf::from(v)),
            _ => usage(),
        }
    }
    let (Some(base), Some(pak), Some(out)) = (base, pak, out) else { usage() };
    // the hires pack first, then the retail paks to look the originals up in
    let mut paks = vec![ZipArchive::open(&pak)?];
    for p in pack::retail_paks(&base)? {
        paks.push(ZipArchive::open(&p)?);
    }
    let mut original: HashMap<String, (usize, ZipEntry)> = HashMap::new();
    for (i, a) in paks.iter().enumerate().skip(1) {
        for e in a.entries() {
            original.insert(e.name.clone(), (i, e.clone()));
        }
    }
    let jobs: Vec<pack::Job> = paks[0]
        .entries()
        .iter()
        .map(|e| pack::Job { out_name: e.name.clone(), pak: 0, name: e.name.clone(), entry: e.clone() })
        .collect();
    println!("{} files", jobs.len());
    let n = pack::build_raw(&paks, &jobs, &out, |job, data| {
        let as_is = || Some(data.to_vec());
        let Some((i, o)) = original.get(&job.name) else { return as_is() };
        let (Some(up), Some(orig)) = (pack::decode(&job.name, data), paks[*i].read(o).ok().and_then(|b| pack::decode(&job.name, &b))) else {
            return as_is();
        };
        let (w, h, bw, bh) = (orig.width as usize, orig.height as usize, up.width as usize, up.height as usize);
        let Some(fixed) = back_project(&orig.data, w, h, &up.data, bw, bh, wraps(&job.name)) else { return as_is() };
        if job.name.ends_with(".jpg") {
            jpeg(&fixed, bw, bh).or_else(as_is)
        } else if data.get(16) == Some(&32) {
            Some(tga32(&fixed, bw, bh))
        } else {
            let rgb: Vec<u8> = fixed.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
            Some(tga24(&rgb, bw, bh))
        }
    })?;
    println!("wrote {} ({n} files, {} MiB)", out.display(), std::fs::metadata(&out)?.len() >> 20);
    Ok(())
}
