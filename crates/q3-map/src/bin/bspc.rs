//! `bspc`: the same command line as the C tool (only the Quake 3
//! `-bsp2aas` path is ported).

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = q3_map::aas::main(&args) {
        eprintln!("ERROR: {}", e.0);
        std::process::exit(1);
    }
}
