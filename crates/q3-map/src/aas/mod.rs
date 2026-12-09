//! Quake III BSP to bot navigation compiler (code/bspc).
mod areas;
mod backend;
mod brush;
mod config;
mod csg;
mod files;
mod input;
mod optimize;
mod planes;
mod portals;
mod store;
mod tree;
mod winding;
use crate::{Error, Result, bspfile::BspFile, threads::Threads};
use std::path::PathBuf;
#[derive(Default)]
struct Options {
    threads: Threads,
    cfg: Option<String>,
    output: Option<PathBuf>,
    optimize: bool,
    force: bool,
    grapple: bool,
    quiet: bool,
    capsule: bool,
    nocsg: bool,
    breadth: bool,
}
/// `main` (bspc.c), Quake 3 `-bsp2aas` command.
/// Includes `Q3_LoadBSPFile`, `Q3_SwapBSPFile`, `Q3_CopyLump`, `AAS_WriteAASFile`, `AAS_WriteAASLump`, `AAS_DData`, `AAS_SwapAASData`, `ThreadSetDefault`.
pub fn main(args: &[String]) -> Result<()> {
    let mut o = Options::default();
    let mut files = vec![];
    let mut it = args.iter().peekable();
    while let Some(a) = it.next() {
        let mut val = || {
            it.next()
                .ok_or_else(|| Error(format!("missing argument to {a}")))
        };
        match a.to_ascii_lowercase().as_str() {
            "-threads" => o.threads = Threads::from_arg(crate::cmdlib::atoi(val()?)),
            "-cfg" => o.cfg = Some(val()?.clone()),
            "-output" => o.output = Some(PathBuf::from(val()?)),
            "-optimize" => o.optimize = true,
            "-forcesidesvisible" => o.force = true,
            "-grapplereach" => o.grapple = true,
            "-noverbose" => o.quiet = true,
            "-capsule" => o.capsule = true,
            "-nocsg" => o.nocsg = true,
            // These switches affect bsp2map and the older map loaders only.
            "-nobrushmerge" | "-noliquids" => {}
            "-breadthfirst" => o.breadth = true,
            "-freetree" => {}
            "-bsp2aas" => {
                while it.peek().is_some_and(|s| !s.starts_with('-')) {
                    files.push(PathBuf::from(it.next().unwrap()));
                }
            }
            _ => return Err(Error(format!("unknown bspc parameter {a}"))),
        }
    }
    if files.is_empty() {
        return Err(Error(
            "usage: bspc [options] -bsp2aas file.bsp [...]".into(),
        ));
    }
    for pattern in files {
        for source in files::sources(&pattern)? {
            let path = &source.path;
            let bytes = source.bytes()?;
            let mut output = source.output;
            if let Some(dir) = &o.output {
                output = dir.join(output.file_name().unwrap())
            } else if source.archive.is_some() {
                std::fs::create_dir_all(output.parent().unwrap())
                    .map_err(|e| Error(e.to_string()))?;
            }
            let bsp = BspFile::load(&bytes)?;
            let (mut imp, checksum) = backend::Imports::load(path, bytes, o.capsule)?;
            let mut cfg = if let Some(name) = &o.cfg {
                config::load(name, &mut imp)?
            } else {
                config::Config::default()
            };
            let es = input::entities(&bsp.entities)?;
            let sides = input::visible_sides(&bsp, o.force)?;
            let mut map = brush::Map::load(&bsp, &es, &sides, &cfg, o.capsule)?;
            drop(bsp);
            if !o.quiet {
                println!(
                    "{} brush sides textured out of {}\n{} map brushes, {} map planes",
                    sides.iter().filter(|v| **v).count(),
                    sides.len(),
                    map.brushes.len(),
                    map.planes.data.len()
                );
            }
            let all = cfg.bboxes.iter().fold(0, |v, b| v | b.presencetype);
            let mut tree = tree::build(&mut map, all, o.threads, o.nocsg, o.breadth)?;
            let mut portals = portals::Portals::build(&mut tree, &mut map.planes)?;
            portals.fill(&mut tree, &map.planes, &es, &output)?;
            areas::refine(&mut tree, &mut portals, &mut map.planes, &cfg)?;
            let mut world = store::store(&tree, &portals, &map.planes, &cfg, all);
            drop((tree, portals, map));
            cfg.vars
                .set("grapplereach", if o.grapple { "1" } else { "0" });
            backend::reach_and_clusters(&mut world, &mut imp, checksum, &mut cfg.vars);
            if o.optimize {
                optimize::optimize(&mut world)
            }
            world.validate_aas_data().map_err(Error)?;

            std::fs::write(&output, world.aas_file_bytes())
                .map_err(|e| Error(format!("{}: {e}", output.display())))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
