//! `fvdata <base path> [--no-arena]`: writes Ferrovane's data into
//! `<base path>/ferrovane`, with the arena compiled (BSP, vis, light) unless
//! `--no-arena`.

fn main() {
    let Some(base) = std::env::args().nth(1) else {
        eprintln!("usage: fvdata <base path>");
        std::process::exit(2);
    };
    let game = std::path::Path::new(&base).join(fv_content::DIR);
    if let Err(e) = fv_content::build(&game) {
        eprintln!("fvdata: {}: {e}", game.display());
        std::process::exit(1);
    }
    if !std::env::args().any(|a| a == "--no-arena") {
        let scratch = std::env::temp_dir().join(format!("fvdata-{}", std::process::id()));
        let built = fv_content::arena::build(&game, &scratch, 512, true);
        if std::env::var_os("FVDATA_KEEP").is_none() {
            let _ = std::fs::remove_dir_all(&scratch);
        }
        match built {
            Ok(b) => println!("{}", b.bsp.display()),
            Err(e) => {
                eprintln!("fvdata: arena: {e}");
                std::process::exit(1);
            }
        }
    }
    println!("{}", game.display());
}
