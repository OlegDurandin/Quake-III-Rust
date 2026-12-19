//! PNG loading (ioq3's `LoadPNG`, code/renderercommon/tr_image_png.c; not
//! in 1.32). ioq3 added it to the image loaders after `.jpg`; this port
//! uses it for the material maps and the glTF textures of stage 4 (no
//! retail file is a PNG). The decoding is the `png` crate's, not ioq3's own
//! inflater; the result is the same: RGBA, 8 bits a channel, palettes,
//! greyscale and `tRNS` transparency expanded, 16-bit channels cut to 8.

use q3_common::drop_error;
use q3_common::error::Q3Result;

use crate::tr_image::RawImage;

/// The largest side of an image this loader accepts (ioq3 has no limit
/// but the allocation; a hostile header could ask for gigabytes).
const MAX_SIDE: u32 = 16384;

/// `LoadPNG`: decodes a .png file to RGBA. Corrupt or unsupported files
/// are `ERR_DROP` errors, as ioq3's.
pub fn load_png(name: &str, buf: &[u8]) -> Q3Result<RawImage> {
    match decode(buf) {
        Ok(image) => Ok(image),
        Err(e) => drop_error!("LoadPNG: {name}: {e}"),
    }
}

fn decode(buf: &[u8]) -> Result<RawImage, String> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(buf));
    // palettes, low bit depths and tRNS to 8-bit RGB(A) or grey(+alpha);
    // 16-bit channels to 8
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let (w, h) = {
        let info = reader.info();
        (info.width, info.height)
    };
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
        return Err(format!("bad size {w}x{h}"));
    }
    let size = reader.output_buffer_size().ok_or("image too large")?;
    let mut raw = vec![0; size];
    let frame = reader.next_frame(&mut raw).map_err(|e| e.to_string())?;
    let raw = &raw[..frame.buffer_size()];
    let n = w as usize * h as usize;
    let mut data = Vec::with_capacity(n * 4);
    match frame.color_type {
        png::ColorType::Rgba => data.extend_from_slice(&raw[..n * 4]),
        png::ColorType::Rgb => raw[..n * 3].as_chunks::<3>().0.iter().for_each(|p| data.extend_from_slice(&[p[0], p[1], p[2], 255])),
        png::ColorType::GrayscaleAlpha => raw[..n * 2].as_chunks::<2>().0.iter().for_each(|p| data.extend_from_slice(&[p[0], p[0], p[0], p[1]])),
        png::ColorType::Grayscale => raw[..n].iter().for_each(|&g| data.extend_from_slice(&[g, g, g, 255])),
        png::ColorType::Indexed => return Err("palette not expanded".into()),
    }
    Ok(RawImage { data, width: w as i32, height: h as i32 })
}

/// Encodes RGBA (8 bits a channel) as a PNG, for the content tools and the
/// tests.
pub fn encode_png(rgba: &[u8], width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut e = png::Encoder::new(&mut out, width, height);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        let mut w = e.write_header().expect("png header");
        w.write_image_data(rgba).expect("png data");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let rgba: Vec<u8> = (0..4 * 3 * 4).map(|i| (i * 7) as u8).collect();
        let png = encode_png(&rgba, 4, 3);
        let img = load_png("t.png", &png).unwrap();
        assert_eq!((img.width, img.height), (4, 3));
        assert_eq!(img.data, rgba);
    }

    #[test]
    fn grey_and_rgb_are_expanded() {
        for (color, px, want) in [(png::ColorType::Grayscale, vec![9u8], [9u8, 9, 9, 255]), (png::ColorType::Rgb, vec![1, 2, 3], [1, 2, 3, 255])] {
            let mut out = Vec::new();
            {
                let mut e = png::Encoder::new(&mut out, 1, 1);
                e.set_color(color);
                e.set_depth(png::BitDepth::Eight);
                e.write_header().unwrap().write_image_data(&px).unwrap();
            }
            assert_eq!(load_png("t.png", &out).unwrap().data, want);
        }
    }

    #[test]
    fn corrupt_files_are_errors() {
        let png = encode_png(&[0; 16], 2, 2);
        assert!(load_png("t.png", &png[..20]).is_err());
        assert!(load_png("t.png", b"not a png").is_err());
    }
}
