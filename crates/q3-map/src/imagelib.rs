//! Image loading for the map tools: port of `LoadTGABuffer` / `LoadTGA` /
//! `WriteTGA` from `common/imagelib.c`, JPEG decoding, and the image lookup
//! of q3map's `LoadShaderImage` / `LoadImageFile` (q3map/shaders.c).
//!
//! JPEG is a deliberate improvement: q3map 1.0s decoded JPEG only in its
//! Windows build (`LoadJPGBuff` is `#ifdef _WIN32`); elsewhere a shader
//! whose only image was a .jpg got garbage pixels. Here .jpg files are
//! decoded with `jpeg-decoder` (results may differ from the retail libjpeg
//! by a unit in the last place on some pixels).

use std::path::Path;

use crate::cmdlib::{Error, Result, default_extension};

/// An RGBA8 image, rows top to bottom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    pub width: usize,
    pub height: usize,
    /// `width * height * 4` bytes, RGBA.
    pub pixels: Vec<u8>,
}

impl Image {
    /// RGBA of pixel `(x, y)`.
    pub fn pixel(&self, x: usize, y: usize) -> [u8; 4] {
        let o = (y * self.width + x) * 4;
        [
            self.pixels[o],
            self.pixels[o + 1],
            self.pixels[o + 2],
            self.pixels[o + 3],
        ]
    }
}

/// `LoadTGABuffer`: decodes a TGA of type 2 (RGB), 3 (grey) or 10 (RLE
/// RGB) with 24 or 32 bits (8 for grey).
///
/// Like C, the origin bit of the attributes byte is ignored: rows are
/// always read bottom-up. Unlike C (which reads past the buffer), a
/// truncated file is an error.
pub fn load_tga_buffer(buffer: &[u8]) -> Result<Image> {
    let mut r = Reader { b: buffer, p: 0 };
    let id_length = r.u8()?;
    let colormap_type = r.u8()?;
    let image_type = r.u8()?;
    let _colormap_index = r.u16()?;
    let _colormap_length = r.u16()?;
    let _colormap_size = r.u8()?;
    let _x_origin = r.u16()?;
    let _y_origin = r.u16()?;
    let width = r.u16()? as usize;
    let height = r.u16()? as usize;
    let pixel_size = r.u8()?;
    let _attributes = r.u8()?;

    if image_type != 2 && image_type != 10 && image_type != 3 {
        return Err(Error::new(
            "LoadTGA: Only type 2 (RGB), 3 (gray), and 10 (RGB) TGA images supported",
        ));
    }
    if colormap_type != 0 {
        return Err(Error::new("LoadTGA: colormaps not supported"));
    }
    if pixel_size != 32 && pixel_size != 24 && image_type != 3 {
        return Err(Error::new(
            "LoadTGA: Only 32 or 24 bit images supported (no colormaps)",
        ));
    }

    let (columns, rows) = (width, height);
    // C mallocs without clearing; pixels of unsupported sizes stay 0 here
    let mut pic = vec![0u8; columns * rows * 4];
    r.p += id_length as usize; // skip TARGA image comment

    if image_type == 2 || image_type == 3 {
        // Uncompressed RGB or gray scale image
        for row in (0..rows).rev() {
            let mut o = row * columns * 4;
            for _ in 0..columns {
                match pixel_size {
                    8 => {
                        let v = r.u8()?;
                        pic[o..o + 4].copy_from_slice(&[v, v, v, 255]);
                        o += 4;
                    }
                    24 => {
                        let (b, g, rr) = (r.u8()?, r.u8()?, r.u8()?);
                        pic[o..o + 4].copy_from_slice(&[rr, g, b, 255]);
                        o += 4;
                    }
                    32 => {
                        let (b, g, rr, a) = (r.u8()?, r.u8()?, r.u8()?, r.u8()?);
                        pic[o..o + 4].copy_from_slice(&[rr, g, b, a]);
                        o += 4;
                    }
                    _ => {} // C: nothing read, pixbuf not advanced
                }
            }
        }
    } else {
        // Runlength encoded RGB images
        let (mut red, mut green, mut blue, mut alpha) = (0u8, 0u8, 0u8, 0xffu8);
        let mut row = rows as isize - 1;
        'rows: while row >= 0 {
            let mut o = row as usize * columns * 4;
            let mut column = 0;
            while column < columns {
                let header = r.u8()?;
                let size = 1 + (header & 0x7f) as usize;
                if header & 0x80 != 0 {
                    // run-length packet
                    match pixel_size {
                        24 => {
                            blue = r.u8()?;
                            green = r.u8()?;
                            red = r.u8()?;
                            alpha = 255;
                        }
                        32 => {
                            blue = r.u8()?;
                            green = r.u8()?;
                            red = r.u8()?;
                            alpha = r.u8()?;
                        }
                        _ => {}
                    }
                    for _ in 0..size {
                        pic[o..o + 4].copy_from_slice(&[red, green, blue, alpha]);
                        o += 4;
                        column += 1;
                        if column == columns {
                            // run spans across rows
                            column = 0;
                            if row > 0 {
                                row -= 1;
                            } else {
                                break 'rows;
                            }
                            o = row as usize * columns * 4;
                        }
                    }
                } else {
                    // non run-length packet
                    for _ in 0..size {
                        match pixel_size {
                            24 => {
                                let (b, g, rr) = (r.u8()?, r.u8()?, r.u8()?);
                                pic[o..o + 4].copy_from_slice(&[rr, g, b, 255]);
                                o += 4;
                            }
                            32 => {
                                let (b, g, rr, a) = (r.u8()?, r.u8()?, r.u8()?, r.u8()?);
                                pic[o..o + 4].copy_from_slice(&[rr, g, b, a]);
                                o += 4;
                            }
                            _ => {}
                        }
                        column += 1;
                        if column == columns {
                            // pixel packet run spans across rows
                            column = 0;
                            if row > 0 {
                                row -= 1;
                            } else {
                                break 'rows;
                            }
                            o = row as usize * columns * 4;
                        }
                    }
                }
            }
            // C: the for-loop's row-- after the inner loop finished a row
            row -= 1;
        }
    }
    Ok(Image {
        width: columns,
        height: rows,
        pixels: pic,
    })
}

struct Reader<'a> {
    b: &'a [u8],
    p: usize,
}

impl Reader<'_> {
    fn u8(&mut self) -> Result<u8> {
        let v = *self
            .b
            .get(self.p)
            .ok_or_else(|| Error::new("LoadTGA: truncated file"))?;
        self.p += 1;
        Ok(v)
    }
    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from(self.u8()?) | (u16::from(self.u8()?) << 8))
    }
}

/// `LoadTGA`: reads and decodes a .tga file.
pub fn load_tga(path: impl AsRef<Path>) -> Result<Image> {
    let p = path.as_ref();
    let buf = std::fs::read(p).map_err(|_| Error(format!("Couldn't read {}", p.display())))?;
    load_tga_buffer(&buf)
}

/// `WriteTGA`: encodes RGBA as an uncompressed 32-bit bottom-up TGA
/// (C writes `data` rows in order, so row 0 of `data` becomes the bottom row).
pub fn write_tga_buffer(data: &[u8], width: usize, height: usize) -> Vec<u8> {
    let mut out = vec![0u8; 18];
    out[2] = 2; // uncompressed type
    out[12] = (width & 255) as u8;
    out[13] = (width >> 8) as u8;
    out[14] = (height & 255) as u8;
    out[15] = (height >> 8) as u8;
    out[16] = 32; // pixel size
    for px in data[..width * height * 4].as_chunks::<4>().0 {
        out.extend_from_slice(&[px[2], px[1], px[0], px[3]]);
    }
    out
}

/// `WriteTGA` to a file.
pub fn write_tga(path: impl AsRef<Path>, data: &[u8], width: usize, height: usize) -> Result<()> {
    std::fs::write(path, write_tga_buffer(data, width, height))?;
    Ok(())
}

/// `LoadJPGBuff` (Windows-only in q3map 1.0s): decodes a JPEG to RGBA
/// (alpha 255).
pub fn load_jpg_buffer(buffer: &[u8]) -> Result<Image> {
    let mut decoder = jpeg_decoder::Decoder::new(buffer);
    let data = decoder
        .decode()
        .map_err(|e| Error(format!("LoadJPG: {e}")))?;
    let info = decoder
        .info()
        .ok_or_else(|| Error::new("LoadJPG: no image information"))?;
    let (w, h) = (info.width as usize, info.height as usize);
    let mut pixels = Vec::with_capacity(w * h * 4);
    match info.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => {
            for p in data.as_chunks::<3>().0.iter().take(w * h) {
                pixels.extend_from_slice(&[p[0], p[1], p[2], 255]);
            }
        }
        jpeg_decoder::PixelFormat::L8 => {
            for &l in data.iter().take(w * h) {
                pixels.extend_from_slice(&[l, l, l, 255]);
            }
        }
        jpeg_decoder::PixelFormat::CMYK32 => {
            for p in data.as_chunks::<4>().0.iter().take(w * h) {
                let k = 255 - u32::from(p[3]);
                let c = |v: u8| ((255 - u32::from(v)) * k / 255) as u8;
                pixels.extend_from_slice(&[c(p[0]), c(p[1]), c(p[2]), 255]);
            }
        }
        jpeg_decoder::PixelFormat::L16 => {
            return Err(Error::new("LoadJPG: 16 bit greyscale is not supported"));
        }
    }
    if pixels.len() != w * h * 4 {
        return Err(Error::new("LoadJPG: truncated image data"));
    }
    Ok(Image {
        width: w,
        height: h,
        pixels,
    })
}

/// Decodes TGA or JPEG by content (JPEG starts with `FF D8`), whatever the
/// file name says.
pub fn load_image_buffer(buffer: &[u8]) -> Result<Image> {
    if buffer.starts_with(&[0xff, 0xd8]) {
        load_jpg_buffer(buffer)
    } else {
        load_tga_buffer(buffer)
    }
}

/// Where images come from: the files of a game directory (what q3map 1.0s
/// does off Windows), or anything else (e.g. pk3 archives) through a
/// closure. Paths are game-relative (`textures/base_wall/a.tga`).
pub trait ImageSource {
    /// The bytes of the game-relative file `qpath`, if it exists.
    fn read(&mut self, qpath: &str) -> Option<Vec<u8>>;
}

/// Reads images from a game directory on disk (`gamedir` + qpath).
#[derive(Debug, Clone)]
pub struct DirSource<'a>(pub &'a Path);

impl ImageSource for DirSource<'_> {
    fn read(&mut self, qpath: &str) -> Option<Vec<u8>> {
        std::fs::read(self.0.join(qpath)).ok()
    }
}

impl<F: FnMut(&str) -> Option<Vec<u8>>> ImageSource for F {
    fn read(&mut self, qpath: &str) -> Option<Vec<u8>> {
        self(qpath)
    }
}

/// `LoadImageFile`: tries `name` (expected to end in a 3-letter extension,
/// `.tga` or `.TGA`); if missing, the same name with the last three
/// characters replaced by `jpg`. Returns the name found and the decoded
/// image. A file that exists but fails to decode is an error (C would
/// produce garbage).
pub fn load_image_file(src: &mut dyn ImageSource, name: &str) -> Result<Option<(String, Image)>> {
    if let Some(buf) = src.read(name) {
        return load_image_buffer(&buf).map(|i| Some((name.to_owned(), i)));
    }
    if name.len() < 3 || !name.is_char_boundary(name.len() - 3) {
        return Ok(None);
    }
    let jpg = format!("{}jpg", &name[..name.len() - 3]);
    match src.read(&jpg) {
        Some(buf) => load_jpg_buffer(&buf).map(|i| Some((jpg, i))),
        None => Ok(None),
    }
}

/// `LoadShaderImage`'s search: the `q3map_lightimage`, then the
/// `qer_editorimage` (each with `.tga` added when they have no extension),
/// then `<shader>.tga`, then `<shader>.TGA`; each also tried as `.jpg`
/// ([`load_image_file`]). Empty strings are skipped. `None` means C's
/// "WARNING: Couldn't find image for shader" case (C then uses a white
/// 64x64 image; see [`missing_image`]).
pub fn load_shader_image(
    src: &mut dyn ImageSource,
    lightimage: &str,
    editorimage: &str,
    shader: &str,
) -> Result<Option<(String, Image)>> {
    for named in [lightimage, editorimage] {
        if !named.is_empty()
            && let Some(found) = load_image_file(src, &default_extension(named, ".tga"))?
        {
            return Ok(Some(found));
        }
    }
    // just try the shader name with a .tga
    // on unix, we have case sensitivity problems...
    for ext in [".tga", ".TGA"] {
        if let Some(found) = load_image_file(src, &format!("{shader}{ext}"))? {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

/// The image `LoadShaderImage` uses when nothing is found: 64x64 white.
pub fn missing_image() -> Image {
    Image {
        width: 64,
        height: 64,
        pixels: vec![255; 64 * 64 * 4],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(image_type: u8, w: u16, h: u16, bits: u8) -> Vec<u8> {
        let mut b = vec![0u8; 18];
        b[2] = image_type;
        b[12..14].copy_from_slice(&w.to_le_bytes());
        b[14..16].copy_from_slice(&h.to_le_bytes());
        b[16] = bits;
        b
    }

    #[test]
    fn tga_uncompressed_24_and_32() {
        // 2x2, bottom row first (BGR)
        let mut b = header(2, 2, 2, 24);
        b.extend_from_slice(&[0, 0, 255, 0, 255, 0]); // bottom: red, green
        b.extend_from_slice(&[255, 0, 0, 255, 255, 255]); // top: blue, white
        let img = load_tga_buffer(&b).unwrap();
        assert_eq!((img.width, img.height), (2, 2));
        assert_eq!(img.pixel(0, 0), [0, 0, 255, 255]);
        assert_eq!(img.pixel(1, 0), [255, 255, 255, 255]);
        assert_eq!(img.pixel(0, 1), [255, 0, 0, 255]);
        assert_eq!(img.pixel(1, 1), [0, 255, 0, 255]);

        let mut b = header(2, 1, 1, 32);
        b[0] = 3; // id field
        b.extend_from_slice(b"abc");
        b.extend_from_slice(&[1, 2, 3, 4]);
        assert_eq!(load_tga_buffer(&b).unwrap().pixels, vec![3, 2, 1, 4]);

        // round trip through WriteTGA (which writes rows bottom-up)
        let data: Vec<u8> = (0..2 * 3 * 4).map(|i| i as u8).collect();
        let back = load_tga_buffer(&write_tga_buffer(&data, 2, 3)).unwrap();
        // row 0 of data is the bottom row, so the image comes back flipped
        for y in 0..3 {
            assert_eq!(
                &back.pixels[y * 8..y * 8 + 8],
                &data[(2 - y) * 8..(2 - y) * 8 + 8]
            );
        }
    }

    #[test]
    fn tga_grey_and_rle() {
        let mut b = header(3, 2, 1, 8);
        b.extend_from_slice(&[7, 9]);
        assert_eq!(
            load_tga_buffer(&b).unwrap().pixels,
            vec![7, 7, 7, 255, 9, 9, 9, 255]
        );

        // 3x2 RLE: a run of 4 red spanning rows, then 2 raw pixels
        let mut b = header(10, 3, 2, 24);
        b.extend_from_slice(&[0x83, 0, 0, 255]);
        b.extend_from_slice(&[0x01, 0, 255, 0, 255, 0, 0]);
        let img = load_tga_buffer(&b).unwrap();
        // bottom row (y=1) all red, top row: red, green, blue
        assert_eq!(img.pixel(0, 1), [255, 0, 0, 255]);
        assert_eq!(img.pixel(2, 1), [255, 0, 0, 255]);
        assert_eq!(img.pixel(0, 0), [255, 0, 0, 255]);
        assert_eq!(img.pixel(1, 0), [0, 255, 0, 255]);
        assert_eq!(img.pixel(2, 0), [0, 0, 255, 255]);

        assert!(load_tga_buffer(&header(1, 1, 1, 8)).is_err());
        assert!(load_tga_buffer(&header(2, 4, 4, 24)).is_err()); // truncated
    }

    #[test]
    fn shader_image_lookup() {
        let mut tga = header(2, 1, 1, 24);
        tga.extend_from_slice(&[1, 2, 3]);
        let mut files = std::collections::HashMap::new();
        files.insert("textures/a/b.TGA".to_owned(), tga.clone());
        files.insert("textures/ed/img.tga".to_owned(), tga);
        let mut src = |q: &str| files.get(q).cloned();
        let (name, img) = load_shader_image(&mut src, "", "", "textures/a/b")
            .unwrap()
            .unwrap();
        assert_eq!(name, "textures/a/b.TGA");
        assert_eq!(img.pixels, vec![3, 2, 1, 255]);
        let (name, _) = load_shader_image(&mut src, "", "textures/ed/img", "textures/a/b")
            .unwrap()
            .unwrap();
        assert_eq!(name, "textures/ed/img.tga");
        assert!(
            load_shader_image(&mut src, "", "", "textures/none")
                .unwrap()
                .is_none()
        );
    }
}
