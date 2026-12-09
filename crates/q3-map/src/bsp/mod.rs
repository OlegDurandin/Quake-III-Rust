//! q3map's BSP stage (`q3map <file.map>`): map parsing, brushes, the BSP
//! tree, portals, flood fill and leak detection, surfaces, T-junctions,
//! fog, patches, misc_model and writing the .bsp and .prt files.
//! Port of q3map/bsp.c and the files it drives.

/// `BspMain`: `q3map [options] <file.map>`. `args` excludes the program
/// name.
pub fn main(_args: &[String]) -> crate::Result<()> {
    Err(crate::Error("q3map: the BSP stage is not ported yet".into()))
}
