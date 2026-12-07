//! JPEG loading (`LoadJPG`, via the `jpeg-decoder` crate instead of the
//! bundled libjpeg) and saving (`SaveJPG`, for `screenshotJPEG`; there is
//! no encoder dependency, so this needs a small baseline JPEG encoder).
//! Group A.

use q3_common::error::Q3Result;

use crate::tr_image::RawImage;

/// `LoadJPG`: decodes a .jpg file to RGBA (alpha 255).
pub fn load_jpg(name: &str, buf: &[u8]) -> Q3Result<RawImage> {
    let _ = name;
    let _decoder = jpeg_decoder::Decoder::new(buf);
    todo!("LoadJPG")
}

/// `SaveJPG`: encodes `width * height` RGB pixels (bottom-up rows, as
/// `glReadPixels` returns them, like C) with `quality` 0..=100. The caller
/// writes the file (`ri.FS_WriteFile`).
pub fn save_jpg(quality: i32, width: i32, height: i32, rgb: &[u8]) -> Vec<u8> {
    let _ = (quality, width, height, rgb);
    todo!("SaveJPG")
}
