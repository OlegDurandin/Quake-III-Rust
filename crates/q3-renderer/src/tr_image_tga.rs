//! TGA loader (`LoadTGA` of tr_image.c; ioq3 `tr_image_tga.c` has the
//! bounds-checked version to adopt). Group A.

use q3_common::error::Q3Result;

use crate::tr_image::RawImage;

/// `LoadTGA`: decodes a .tga file (types 2, 3 and RLE 10) to RGBA.
/// Unsupported formats are `ERR_DROP` errors, as in C.
pub fn load_tga(name: &str, buf: &[u8]) -> Q3Result<RawImage> {
    let _ = (name, buf);
    todo!("LoadTGA")
}
