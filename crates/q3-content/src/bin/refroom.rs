//! `refroom <dir> [--no-light] [--size N]`: writes and compiles the
//! reference room under `<dir>/quake3/baseq3/`. Play it with
//! `quake3 +set fs_homepath <dir>/quake3 +devmap refroom` (the retail
//! `baseq3` still supplies the game's own data).

fn main() {
    let mut args = std::env::args().skip(1);
    let mut dir = None;
    let mut light = true;
    let mut size = 512;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--no-light" => light = false,
            "--size" => size = args.next().and_then(|s| s.parse().ok()).unwrap_or(512),
            _ => dir = Some(a),
        }
    }
    let Some(dir) = dir else {
        eprintln!("usage: refroom <dir> [--no-light] [--size N]");
        std::process::exit(2);
    };
    let dir = std::path::absolute(&dir).expect("output directory");
    let t = std::time::Instant::now();
    match q3_content::room::build(&dir, size, light) {
        Ok(b) => println!("{} in {:.1} s; fs_homepath {}", b.bsp.display(), t.elapsed().as_secs_f32(), b.home.display()),
        Err(e) => {
            eprintln!("refroom: {e}");
            std::process::exit(1);
        }
    }
}
