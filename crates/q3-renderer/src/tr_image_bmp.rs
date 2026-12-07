//! BMP loader (`LoadBMP` of tr_image.c; ioq3 `tr_image_bmp.c` has the
//! bounds checks to adopt). Group A.

use q3_common::error::Q3Result;

use crate::tr_image::RawImage;

/// `LoadBMP`: decodes an 8 or 24 bit .bmp to RGBA.
pub fn load_bmp(name: &str, buf: &[u8]) -> Q3Result<RawImage> {
    let _ = (name, buf);
    todo!("LoadBMP")
}
