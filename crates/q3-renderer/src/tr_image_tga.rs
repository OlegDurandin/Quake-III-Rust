//! TGA loader (`LoadTGA` of tr_image.c, with the bounds checks of ioq3's
//! `tr_image_tga.c`). Group A.

use q3_common::drop_error;
use q3_common::error::Q3Result;
use q3_shared::com_printf;

use crate::tr_image::RawImage;

/// `sizeof(TargaHeader)` on disk.
const TGA_HEADER_SIZE: usize = 18;

/// Reads one source pixel of `pixel_size` bits as RGBA.
#[inline]
fn read_pixel(p: &[u8], pixel_size: u8) -> [u8; 4] {
    match pixel_size {
        8 => [p[0], p[0], p[0], 255],
        24 => [p[2], p[1], p[0], 255],
        _ => [p[2], p[1], p[0], p[3]],
    }
}

/// `LoadTGA`: decodes a .tga file (types 2, 3 and RLE 10) to RGBA, bottom
/// row first in the file (the origin bit is ignored with a warning, as in
/// C). Unsupported formats are `ERR_DROP` errors, as in C.
///
/// ioq3 fixes: the header, the image comment and the pixel data are
/// checked against the file size ("file truncated"), and zero or
/// overflowing image sizes are rejected; 1.32 read past the buffer.
pub fn load_tga(name: &str, buf: &[u8]) -> Q3Result<RawImage> {
    if buf.len() < TGA_HEADER_SIZE {
        drop_error!("LoadTGA: header too short ({name})");
    }
    let le16 = |o: usize| u16::from_le_bytes([buf[o], buf[o + 1]]);
    let id_length = buf[0] as usize;
    let colormap_type = buf[1];
    let image_type = buf[2];
    let columns = le16(12) as usize;
    let rows = le16(14) as usize;
    let pixel_size = buf[16];
    let attributes = buf[17];

    if image_type != 2 && image_type != 10 && image_type != 3 {
        drop_error!("LoadTGA: Only type 2 (RGB), 3 (gray), and 10 (RGB) TGA images supported");
    }
    if colormap_type != 0 {
        drop_error!("LoadTGA: colormaps not supported");
    }
    if pixel_size != 32 && pixel_size != 24 && image_type != 3 {
        drop_error!("LoadTGA: Only 32 or 24 bit images supported (no colormaps)");
    }
    // type 3 may still declare an odd pixel size: C errors per pixel
    if pixel_size != 8 && pixel_size != 24 && pixel_size != 32 {
        drop_error!("LoadTGA: illegal pixel_size '{pixel_size}' in file '{name}'");
    }
    if columns == 0 || rows == 0 {
        drop_error!("LoadTGA: {name} has an invalid image size");
    }

    let mut p = TGA_HEADER_SIZE + id_length; // skip the image comment
    if p > buf.len() {
        drop_error!("LoadTGA: header too short ({name})");
    }
    let bpp = pixel_size as usize / 8;
    let rgba = if image_type == 2 || image_type == 3 {
        let size = columns * rows * bpp;
        let Some(source) = buf.get(p..p + size) else {
            drop_error!("LoadTGA: file truncated ({name})");
        };
        let mut pixels = Vec::with_capacity(columns * rows);
        for row in source.rchunks_exact(columns * bpp) {
            match pixel_size {
                32 => pixels.extend(row.as_chunks::<4>().0.iter().map(|&pixel| {
                    let bgra = u32::from_le_bytes(pixel);
                    // The halfword rotation exchanges blue and red. Green and alpha stay in place.
                    ((bgra & 0xff00_ff00) | (bgra.rotate_left(16) & 0x00ff_00ff)).to_le_bytes()
                })),
                24 => pixels.extend(row.as_chunks::<3>().0.iter().map(|&[b, g, r]| [r, g, b, 255])),
                _ => pixels.extend(row.iter().map(|&gray| [gray, gray, gray, 255])),
            }
        }
        pixels.into_flattened()
    } else {
        let mut rgba = vec![0u8; columns * rows * 4];
        // run-length encoded RGB
        if pixel_size == 8 {
            drop_error!("LoadTGA: illegal pixel_size '{pixel_size}' in file '{name}'");
        }
        let mut color = [0u8, 0, 0, 255];
        let mut row = rows as isize - 1;
        'rows: while row >= 0 {
            let mut column = 0;
            let mut out = row as usize * columns * 4;
            while column < columns {
                if p + 1 > buf.len() {
                    drop_error!("LoadTGA: file truncated ({name})");
                }
                let packet_header = buf[p];
                p += 1;
                let packet_size = 1 + (packet_header & 0x7f) as usize;
                let run = packet_header & 0x80 != 0;
                if run {
                    if p + bpp > buf.len() {
                        drop_error!("LoadTGA: file truncated ({name})");
                    }
                    color = read_pixel(&buf[p..], pixel_size);
                    p += bpp;
                } else if p + bpp * packet_size > buf.len() {
                    drop_error!("LoadTGA: file truncated ({name})");
                }
                for _ in 0..packet_size {
                    if !run {
                        color = read_pixel(&buf[p..], pixel_size);
                        p += bpp;
                    }
                    rgba[out..out + 4].copy_from_slice(&color);
                    out += 4;
                    column += 1;
                    if column == columns {
                        // the packet spans across rows
                        column = 0;
                        if row > 0 {
                            row -= 1;
                        } else {
                            break 'rows;
                        }
                        out = row as usize * columns * 4;
                    }
                }
            }
            row -= 1;
        }
        rgba
    };

    if attributes & 0x20 != 0 {
        com_printf!("WARNING: '{name}' TGA file header declares top-down image, ignoring\n");
    }

    Ok(RawImage { data: rgba, width: columns as i32, height: rows as i32 })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(image_type: u8, w: u16, h: u16, bits: u8) -> Vec<u8> {
        let mut v = vec![0u8; 18];
        v[2] = image_type;
        v[12..14].copy_from_slice(&w.to_le_bytes());
        v[14..16].copy_from_slice(&h.to_le_bytes());
        v[16] = bits;
        v
    }

    #[test]
    fn uncompressed_is_flipped_to_top_down() {
        let mut f = header(2, 2, 2, 24);
        // bottom row first: blue, green / red, white (BGR order)
        f.extend_from_slice(&[255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255]);
        let img = load_tga("t", &f).unwrap();
        assert_eq!((img.width, img.height), (2, 2));
        assert_eq!(&img.data[0..8], &[255, 0, 0, 255, 255, 255, 255, 255]);
        assert_eq!(&img.data[8..16], &[0, 0, 255, 255, 0, 255, 0, 255]);
    }

    #[test]
    fn rle_and_truncation() {
        let mut f = header(10, 3, 2, 32);
        // run of 4 red pixels spanning rows, then 2 raw pixels
        f.extend_from_slice(&[0x83, 0, 0, 255, 128]);
        f.extend_from_slice(&[0x01, 1, 2, 3, 4, 5, 6, 7, 8]);
        let img = load_tga("t", &f).unwrap();
        // bottom row (file first) is image row 1
        assert_eq!(&img.data[12..16], &[255, 0, 0, 128]);
        assert_eq!(&img.data[0..4], &[255, 0, 0, 128]);
        assert_eq!(&img.data[4..8], &[3, 2, 1, 4]);
        assert_eq!(&img.data[8..12], &[7, 6, 5, 8]);
        assert!(load_tga("t", &f[..f.len() - 1]).is_err());
        assert!(load_tga("t", &f[..10]).is_err());
        assert!(load_tga("t", &header(1, 2, 2, 8)).is_err());
        assert!(load_tga("t", &header(2, 0, 2, 24)).is_err());
    }
}
