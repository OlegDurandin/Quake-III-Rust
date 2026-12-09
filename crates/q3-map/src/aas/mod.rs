//! bspc's AAS compiler (`bspc -bsp2aas <file.bsp>`): area creation from
//! the BSP brushes, then reachability, clustering and the .aas file from
//! q3-botlib. Port of the Quake 3 path of code/bspc.

/// `main` of bspc.c, the `-bsp2aas` path. `args` excludes the program
/// name.
pub fn main(_args: &[String]) -> crate::Result<()> {
    Err(crate::Error("bspc -bsp2aas is not ported yet".into()))
}
