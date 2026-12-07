//! BMP loader (`LoadBMP` of tr_image.c, with the bounds checks of ioq3's
//! `tr_image_bmp.c`). Group A.

use q3_common::drop_error;
use q3_common::error::Q3Result;

use crate::tr_image::RawImage;

/// The fixed part of `BMPHeader_t` on disk (file header + info header).
const BMP_HEADER_SIZE: usize = 54;

/// `LoadBMP`: decodes an uncompressed 8, 16, 24 or 32 bit .bmp to RGBA.
/// Errors are `ERR_DROP`, as in C.
///
/// ioq3 fixes: the header, palette and pixel data are checked against the
/// file size, the image size is validated, and the pixels are read from
/// `bitmapDataOffset` (1.32 assumed they follow the palette directly,
/// which is where they are in every well-formed file). Deviation: 16 bit
/// (X1R5G5B5) pixels are decoded from the file; 1.32 read them from its
/// own uninitialized output buffer.
pub fn load_bmp(name: &str, buf: &[u8]) -> Q3Result<RawImage> {
    if buf.len() < BMP_HEADER_SIZE {
        drop_error!("LoadBMP: header too short ({name})");
    }
    let le32 = |o: usize| u32::from_le_bytes([buf[o], buf[o + 1], buf[o + 2], buf[o + 3]]);
    let le16 = |o: usize| u16::from_le_bytes([buf[o], buf[o + 1]]);
    let id = [buf[0], buf[1]];
    let file_size = le32(2);
    let bitmap_data_offset = le32(10) as usize;
    let width = le32(18) as i32;
    let height = le32(22) as i32;
    let bits_per_pixel = le16(28);
    let compression = le32(30);

    let mut palette = [[0u8; 4]; 256];
    if bits_per_pixel == 8 {
        if BMP_HEADER_SIZE + 1024 > buf.len() {
            drop_error!("LoadBMP: header too short ({name})");
        }
        for (i, c) in palette.iter_mut().enumerate() {
            c.copy_from_slice(&buf[BMP_HEADER_SIZE + i * 4..BMP_HEADER_SIZE + i * 4 + 4]);
        }
    }
    if bitmap_data_offset > buf.len() {
        drop_error!("LoadBMP: invalid offset value in header ({name})");
    }

    // (sic) '&&': the C check only rejects files matching neither byte
    if id[0] != b'B' && id[1] != b'M' {
        drop_error!("LoadBMP: only Windows-style BMP files supported ({name})");
    }
    if file_size as usize != buf.len() {
        drop_error!(
            "LoadBMP: header size does not match file size ({} vs. {}) ({name})",
            file_size,
            buf.len()
        );
    }
    if compression != 0 {
        drop_error!("LoadBMP: only uncompressed BMP files supported ({name})");
    }
    if bits_per_pixel < 8 {
        drop_error!("LoadBMP: monochrome and 4-bit BMP files not supported ({name})");
    }
    if !matches!(bits_per_pixel, 8 | 16 | 24 | 32) {
        drop_error!("LoadBMP: illegal pixel_size '{bits_per_pixel}' in file '{name}'");
    }

    let columns = width;
    let rows = height.unsigned_abs() as i64;
    let num_pixels = columns as i64 * rows;
    if columns <= 0 || rows == 0 || num_pixels > 0x1FFF_FFFF {
        drop_error!("LoadBMP: {name} has an invalid image size");
    }
    let (columns, rows) = (columns as usize, rows as usize);
    let bpp = bits_per_pixel as usize / 8;
    let mut p = bitmap_data_offset;
    if p + columns * rows * bpp > buf.len() {
        drop_error!("LoadBMP: file truncated ({name})");
    }

    // bottom-up rows, no row padding (as in C)
    let mut rgba = vec![0u8; columns * rows * 4];
    for row in (0..rows).rev() {
        let out = &mut rgba[row * columns * 4..(row + 1) * columns * 4];
        for px in out.as_chunks_mut::<4>().0 {
            let s = &buf[p..p + bpp];
            p += bpp;
            let c = match bits_per_pixel {
                8 => {
                    let pal = palette[s[0] as usize];
                    [pal[2], pal[1], pal[0], 0xff]
                }
                16 => {
                    let v = u16::from_le_bytes([s[0], s[1]]);
                    [
                        ((v & (31 << 10)) >> 7) as u8,
                        ((v & (31 << 5)) >> 2) as u8,
                        ((v & 31) << 3) as u8,
                        0xff,
                    ]
                }
                24 => [s[2], s[1], s[0], 255],
                _ => [s[2], s[1], s[0], s[3]],
            };
            px.copy_from_slice(&c);
        }
    }

    Ok(RawImage { data: rgba, width: columns as i32, height: rows as i32 })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bmp(w: i32, h: i32, bits: u16, pixels: &[u8]) -> Vec<u8> {
        let mut v = vec![0u8; BMP_HEADER_SIZE];
        v[0] = b'B';
        v[1] = b'M';
        let mut offset = BMP_HEADER_SIZE;
        if bits == 8 {
            offset += 1024;
        }
        v[10..14].copy_from_slice(&(offset as u32).to_le_bytes());
        v[14..18].copy_from_slice(&40u32.to_le_bytes());
        v[18..22].copy_from_slice(&w.to_le_bytes());
        v[22..26].copy_from_slice(&h.to_le_bytes());
        v[26..28].copy_from_slice(&1u16.to_le_bytes());
        v[28..30].copy_from_slice(&bits.to_le_bytes());
        if bits == 8 {
            let mut pal = vec![0u8; 1024];
            pal[4..8].copy_from_slice(&[10, 20, 30, 0]); // index 1: BGR
            v.extend_from_slice(&pal);
        }
        v.extend_from_slice(pixels);
        let len = v.len() as u32;
        v[2..6].copy_from_slice(&len.to_le_bytes());
        v
    }

    #[test]
    fn decodes_24_and_8_bit() {
        let img = load_bmp("t", &bmp(1, 2, 24, &[1, 2, 3, 4, 5, 6])).unwrap();
        // first stored row is the bottom row
        assert_eq!(img.data, vec![6, 5, 4, 255, 3, 2, 1, 255]);
        let img = load_bmp("t", &bmp(2, 1, 8, &[1, 0])).unwrap();
        assert_eq!(img.data, vec![30, 20, 10, 255, 0, 0, 0, 255]);
    }

    #[test]
    fn rejects_bad_files() {
        let mut f = bmp(2, 2, 24, &[0; 12]);
        assert!(load_bmp("t", &f[..40]).is_err());
        f[2] = 0; // file size mismatch
        assert!(load_bmp("t", &f).is_err());
        assert!(load_bmp("t", &bmp(4, 4, 24, &[0; 12])).is_err()); // truncated
        assert!(load_bmp("t", &bmp(0, 4, 24, &[])).is_err());
        assert!(load_bmp("t", &bmp(1, 1, 4, &[0])).is_err());
    }
}
