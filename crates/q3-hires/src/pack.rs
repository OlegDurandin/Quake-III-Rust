//! What the tools share: the images of a set of paks as the game sees
//! them, and a pack of files made from each, in parallel.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use q3_common::fs::pk3::{ZipArchive, ZipEntry};
use q3_renderer::tr_image::RawImage;

use crate::zip::StoredZip;

/// The retail paks of a `baseq3` directory (`pak*.pk3`), in the game's
/// order.
pub fn retail_paks(base: &Path) -> io::Result<Vec<PathBuf>> {
    let mut paks: Vec<PathBuf> = std::fs::read_dir(base)?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
                let n = n.to_ascii_lowercase();
                n.starts_with("pak") && n.ends_with(".pk3")
            })
        })
        .collect();
    paks.sort();
    Ok(paks)
}

/// Decodes a .tga or .jpg, or says why not.
pub fn decode(name: &str, data: &[u8]) -> Option<RawImage> {
    let r = if name.ends_with(".jpg") {
        q3_renderer::tr_image_jpg::load_jpg(name, data)
    } else {
        q3_renderer::tr_image_tga::load_tga(name, data)
    };
    r.map_err(|e| eprintln!("{name}: {e:?}")).ok()
}

/// One file to make: its name in the output pack, and the image it is
/// made from (pak index, image name, entry).
pub struct Job {
    pub out_name: String,
    pub pak: usize,
    pub name: String,
    pub entry: ZipEntry,
}

/// The images of `paks` that `wanted` accepts, each as the file `out`
/// names for it: a .tga wins over a .jpg of the same stem, as the game
/// looks for the .tga in every pak first; else the later pak wins.
pub fn jobs(paks: &[ZipArchive], wanted: impl Fn(&str) -> bool, out: impl Fn(&str) -> String) -> Vec<Job> {
    let mut jobs: BTreeMap<String, Job> = BTreeMap::new();
    for (i, pak) in paks.iter().enumerate() {
        for e in pak.entries() {
            if !wanted(&e.name) {
                continue;
            }
            let n = out(&e.name);
            let tga = e.name.ends_with(".tga");
            if !jobs.get(&n).is_some_and(|old| old.name.ends_with(".tga") && !tga) {
                jobs.insert(n.clone(), Job { out_name: n, pak: i, name: e.name.clone(), entry: e.clone() });
            }
        }
    }
    jobs.into_values().collect()
}

/// Writes the pack `out` of `make(job, image)` for each job (none when it
/// returns `None`), on every core; `dump` also writes each file there.
/// Returns how many files it holds.
pub fn build(
    paks: &[ZipArchive],
    jobs: &[Job],
    out: &Path,
    dump: Option<&Path>,
    make: impl Fn(&Job, RawImage) -> Option<Vec<u8>> + Sync,
) -> io::Result<usize> {
    build_files(paks, jobs, out, dump, |job, data| decode(&job.name, data).and_then(|pic| make(job, pic)))
}

/// [`build`] with `make` given each job's file as it is in its pak.
pub fn build_raw(paks: &[ZipArchive], jobs: &[Job], out: &Path, make: impl Fn(&Job, &[u8]) -> Option<Vec<u8>> + Sync) -> io::Result<usize> {
    build_files(paks, jobs, out, None, make)
}

fn build_files(
    paks: &[ZipArchive],
    jobs: &[Job],
    out: &Path,
    dump: Option<&Path>,
    make: impl Fn(&Job, &[u8]) -> Option<Vec<u8>> + Sync,
) -> io::Result<usize> {
    let tmp = out.with_extension("pk3.tmp");
    let zip = Mutex::new(StoredZip::new(io::BufWriter::with_capacity(1 << 22, std::fs::File::create(&tmp)?)));
    let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let failed = Mutex::new(None);
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(4, |n| n.get()) {
            s.spawn(|| {
                while let Some(job) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let Ok(data) = paks[job.pak].read(&job.entry) else {
                        eprintln!("{}: unreadable", job.name);
                        continue;
                    };
                    let Some(file) = make(job, &data) else { continue };
                    if let Some(dir) = dump {
                        let path = dir.join(&job.out_name);
                        let _ = std::fs::create_dir_all(path.parent().unwrap_or(dir));
                        let _ = std::fs::write(path, &file);
                    }
                    if let Err(e) = zip.lock().unwrap().add(&job.out_name, &file) {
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
    std::fs::rename(&tmp, out)?;
    Ok(done.into_inner())
}
