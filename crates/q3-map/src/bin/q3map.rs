//! `q3map`: the same command line as the C tool. `-vis` and `-light` as
//! the first argument select those stages (as q3map/bsp.c `main` does);
//! anything else is the BSP stage.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("-vis") => q3_map::vis::main(&args[1..]),
        Some("-light") => q3_map::light::main(&args[1..]),
        _ => q3_map::bsp::main(&args),
    };
    if let Err(e) = result {
        eprintln!("************ ERROR ************\n{}", e.0);
        std::process::exit(1);
    }
}
