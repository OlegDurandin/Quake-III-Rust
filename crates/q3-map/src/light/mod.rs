//! q3map's light stage (`q3map -light <file.bsp>`): lightmaps, vertex
//! light and the light grid. Port of q3map/light.c, light_trace.c,
//! lightmaps.c.

/// `LightMain`: `q3map -light [options] <file.bsp>`. `args` excludes the
/// program name and the `-light` switch.
pub fn main(_args: &[String]) -> crate::Result<()> {
    Err(crate::Error("q3map -light is not ported yet".into()))
}
