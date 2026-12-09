//! q3map's vis stage (`q3map -vis <file.bsp>`): portal flow over the .prt
//! file, writing the PVS into the BSP. Port of q3map/vis.c, visflow.c.

/// `VisMain`: `q3map -vis [options] <file.bsp>`. `args` excludes the
/// program name and the `-vis` switch.
pub fn main(_args: &[String]) -> crate::Result<()> {
    Err(crate::Error("q3map -vis is not ported yet".into()))
}
