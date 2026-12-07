//! PCX loader (`LoadPCX`, `LoadPCX32` of tr_image.c; ioq3
//! `tr_image_pcx.c` has the bounds checks to adopt). Group A.

use crate::tr_image::RawImage;

/// `LoadPCX`: 8 bit pixels and the 768-byte palette; `None` if the file
/// is bad (C prints a warning and returns NULL).
pub fn load_pcx(name: &str, buf: &[u8]) -> Option<(Vec<u8>, [u8; 768], i32, i32)> {
    let _ = (name, buf);
    todo!("LoadPCX")
}

/// `LoadPCX32`: the PCX expanded to RGBA through its palette.
pub fn load_pcx32(name: &str, buf: &[u8]) -> Option<RawImage> {
    let _ = (name, buf);
    todo!("LoadPCX32")
}
