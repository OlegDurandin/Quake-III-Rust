//! Prints the search path and pak checksums for a Quake 3 installation.
//!
//! usage: cargo run -p q3-common --example fsinfo -- <basepath> [file...]

use q3_common::cvar::Cvars;
use q3_common::fs::{FileSystem, FsConfig, SearchPath};

fn main() {
    let mut args = std::env::args().skip(1);
    let base = args.next().expect("usage: fsinfo <basepath> [file...]");
    let mut cvars = Cvars::new();
    let cfg = FsConfig { base_path: base.clone(), home_path: base };
    let mut fs = FileSystem::new(&mut cvars, &cfg).unwrap_or_else(|e| panic!("{e}"));
    for sp in fs.search_paths() {
        if let SearchPath::Pack(p) = sp {
            println!("{:>12} {:>12} {}/{}", p.checksum, p.pure_checksum, p.gamename, p.basename);
        }
    }
    for f in args {
        match fs.read_file(&f) {
            Some(d) => println!("{f}: {} bytes", d.len()),
            None => println!("{f}: not found"),
        }
    }
    println!("maps: {:?}", &fs.list_files("maps", ".bsp")[..]);
}
