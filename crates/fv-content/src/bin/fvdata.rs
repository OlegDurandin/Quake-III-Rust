//! `fvdata <base path>`: writes Ferrovane's data into `<base path>/ferrovane`.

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
    println!("{}", game.display());
}
