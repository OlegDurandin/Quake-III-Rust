//! PNG loading (ioq3 `tr_image_png.c`, `R_LoadPNG`): retail 1.32 had no
//! PNG support; OpenArena ships some icons as PNG. Every colour type, bit
//! depths 1-16, palette transparency (`tRNS`) and Adam7 interlacing are
//! decoded to 8-bit RGBA, top row first like the other loaders.

use crate::tr_image::RawImage;

const SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];

/// Adam7 passes: (x start, y start, x step, y step).
const ADAM7: [(usize, usize, usize, usize); 7] =
    [(0, 0, 8, 8), (4, 0, 8, 8), (0, 4, 4, 8), (2, 0, 4, 4), (0, 2, 2, 4), (1, 0, 2, 2), (0, 1, 1, 2)];

/// The largest width or height accepted, as ioq3 limits images.
const MAX_SIZE: u32 = 16384;

struct Header {
    width: usize,
    height: usize,
    depth: u8,
    color: u8,
    interlaced: bool,
}

impl Header {
    /// Samples per pixel.
    fn channels(&self) -> usize {
        match self.color {
            0 | 3 => 1,
            2 => 3,
            4 => 2,
            _ => 4,
        }
    }

    /// Bytes in one filtered row of `width` pixels (without the filter byte).
    fn row_bytes(&self, width: usize) -> usize {
        (width * self.channels() * usize::from(self.depth)).div_ceil(8)
    }

    /// Bytes per complete pixel, at least 1 (the filters' left neighbour).
    fn pixel_bytes(&self) -> usize {
        (self.channels() * usize::from(self.depth)).div_ceil(8)
    }
}

/// `R_LoadPNG`: `None` if `buf` isn't a PNG this decoder understands.
pub fn load_png(buf: &[u8]) -> Option<RawImage> {
    if buf.len() < 8 || buf[..8] != SIGNATURE {
        return None;
    }
    let mut header = None;
    let mut palette: &[u8] = &[];
    let mut trns: &[u8] = &[];
    let mut idat = Vec::new();
    let mut p = 8;
    while p + 8 <= buf.len() {
        let len = u32::from_be_bytes(buf[p..p + 4].try_into().ok()?) as usize;
        let kind = &buf[p + 4..p + 8];
        let data = buf.get(p + 8..p.checked_add(8 + len)?)?;
        match kind {
            b"IHDR" if data.len() >= 13 => {
                let w = u32::from_be_bytes(data[0..4].try_into().ok()?);
                let h = u32::from_be_bytes(data[4..8].try_into().ok()?);
                let (depth, color) = (data[8], data[9]);
                let valid = matches!(
                    (color, depth),
                    (0, 1 | 2 | 4 | 8 | 16) | (3, 1 | 2 | 4 | 8) | (2 | 4 | 6, 8 | 16)
                );
                // compression and filter method 0, interlace 0 or 1
                if !valid || w == 0 || h == 0 || w > MAX_SIZE || h > MAX_SIZE || data[10] != 0 || data[11] != 0 || data[12] > 1 {
                    return None;
                }
                header = Some(Header { width: w as usize, height: h as usize, depth, color, interlaced: data[12] == 1 });
            }
            b"PLTE" => palette = data,
            b"tRNS" => trns = data,
            b"IDAT" => idat.extend_from_slice(data),
            b"IEND" => break,
            _ => {}
        }
        p += 12 + len; // length, type, data, CRC
    }
    let h = header?;
    if h.color == 3 && palette.len() < 3 {
        return None;
    }
    let raw = miniz_oxide::inflate::decompress_to_vec_zlib(&idat).ok()?;

    let mut out = vec![0u8; h.width * h.height * 4];
    let mut pos = 0;
    let passes: &[(usize, usize, usize, usize)] = if h.interlaced { &ADAM7 } else { &[(0, 0, 1, 1)] };
    for &(x0, y0, dx, dy) in passes {
        let (pw, ph) = ((h.width + dx - 1 - x0) / dx, (h.height + dy - 1 - y0) / dy);
        if h.width <= x0 || h.height <= y0 || pw == 0 || ph == 0 {
            continue;
        }
        let stride = h.row_bytes(pw);
        let mut prev = vec![0u8; stride];
        for row in 0..ph {
            let filter = *raw.get(pos)?;
            let mut cur = raw.get(pos + 1..pos + 1 + stride)?.to_vec();
            pos += 1 + stride;
            unfilter(filter, &mut cur, &prev, h.pixel_bytes())?;
            for col in 0..pw {
                let (x, y) = (x0 + col * dx, y0 + row * dy);
                let rgba = pixel(&h, &cur, col, palette, trns);
                out[(y * h.width + x) * 4..][..4].copy_from_slice(&rgba);
            }
            prev = cur;
        }
    }
    Some(RawImage { data: out, width: h.width as i32, height: h.height as i32 })
}

/// Undoes the row filter `filter` in place (PNG specification, section 9).
fn unfilter(filter: u8, cur: &mut [u8], prev: &[u8], bpp: usize) -> Option<()> {
    for i in 0..cur.len() {
        let a = if i >= bpp { cur[i - bpp] } else { 0 };
        let b = prev[i];
        let c = if i >= bpp { prev[i - bpp] } else { 0 };
        let add = match filter {
            0 => 0,
            1 => a,
            2 => b,
            3 => ((u16::from(a) + u16::from(b)) / 2) as u8,
            4 => paeth(a, b, c),
            _ => return None,
        };
        cur[i] = cur[i].wrapping_add(add);
    }
    Some(())
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = i16::from(a) + i16::from(b) - i16::from(c);
    let (pa, pb, pc) = ((p - i16::from(a)).abs(), (p - i16::from(b)).abs(), (p - i16::from(c)).abs());
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// Sample `n` of a row, scaled to 8 bits for depths other than palette
/// indices (16-bit samples keep the high byte).
fn sample(h: &Header, row: &[u8], n: usize, scale: bool) -> u8 {
    match h.depth {
        16 => row[n * 2],
        8 => row[n],
        d => {
            let bits = n * usize::from(d);
            let v = (row[bits / 8] >> (8 - usize::from(d) - bits % 8)) & ((1 << d) - 1);
            if scale { (u16::from(v) * 255 / ((1 << d) - 1)) as u8 } else { v }
        }
    }
}

/// The raw (unscaled) value of sample `n`, for comparing with `tRNS`.
fn raw_sample(h: &Header, row: &[u8], n: usize) -> u16 {
    match h.depth {
        16 => u16::from_be_bytes([row[n * 2], row[n * 2 + 1]]),
        _ => u16::from(sample(h, row, n, false)),
    }
}

fn pixel(h: &Header, row: &[u8], col: usize, palette: &[u8], trns: &[u8]) -> [u8; 4] {
    let ch = h.channels();
    let key = |i: usize| trns.get(i * 2..i * 2 + 2).map(|b| u16::from_be_bytes([b[0], b[1]]));
    match h.color {
        0 => {
            let g = sample(h, row, col, true);
            let a = if key(0) == Some(raw_sample(h, row, col)) { 0 } else { 255 };
            [g, g, g, a]
        }
        2 => {
            let rgb = [0, 1, 2].map(|k| sample(h, row, col * ch + k, true));
            let opaque = (0..3).any(|k| key(k) != Some(raw_sample(h, row, col * ch + k)));
            [rgb[0], rgb[1], rgb[2], if trns.len() >= 6 && !opaque { 0 } else { 255 }]
        }
        3 => {
            let i = usize::from(sample(h, row, col, false));
            let rgb = palette.get(i * 3..i * 3 + 3).unwrap_or(&[0, 0, 0]);
            [rgb[0], rgb[1], rgb[2], trns.get(i).copied().unwrap_or(255)]
        }
        4 => {
            let g = sample(h, row, col * 2, true);
            [g, g, g, sample(h, row, col * 2 + 1, true)]
        }
        _ => [0, 1, 2, 3].map(|k| sample(h, row, col * 4 + k, true)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A PNG from raw (unfiltered) rows: filter byte 0 is added per row.
    fn png(w: u32, h: u32, depth: u8, color: u8, chunks: &[(&[u8; 4], Vec<u8>)], rows: &[Vec<u8>]) -> Vec<u8> {
        let mut raw = Vec::new();
        for r in rows {
            raw.push(0);
            raw.extend_from_slice(r);
        }
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&w.to_be_bytes());
        ihdr.extend_from_slice(&h.to_be_bytes());
        ihdr.extend_from_slice(&[depth, color, 0, 0, 0]);
        let mut out = SIGNATURE.to_vec();
        let mut chunk = |kind: &[u8; 4], data: &[u8]| {
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            out.extend_from_slice(kind);
            out.extend_from_slice(data);
            out.extend_from_slice(&[0; 4]); // the CRC isn't checked
        };
        chunk(b"IHDR", &ihdr);
        for (kind, data) in chunks {
            chunk(kind, data);
        }
        chunk(b"IDAT", &miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6));
        chunk(b"IEND", &[]);
        out
    }

    #[test]
    fn rgba8() {
        let img = load_png(&png(2, 1, 8, 6, &[], &[vec![1, 2, 3, 4, 5, 6, 7, 8]])).unwrap();
        assert_eq!((img.width, img.height), (2, 1));
        assert_eq!(img.data, [1, 2, 3, 4, 5, 6, 7, 8]);
    }

    #[test]
    fn palette_with_transparency_and_low_depth() {
        let plte = vec![255, 0, 0, 0, 255, 0];
        let img = load_png(&png(3, 1, 2, 3, &[(b"PLTE", plte), (b"tRNS", vec![128])], &[vec![0b00_01_00_00]])).unwrap();
        assert_eq!(img.data, [255, 0, 0, 128, 0, 255, 0, 255, 255, 0, 0, 128]);
    }

    #[test]
    fn grey16_and_rgb_key() {
        let img = load_png(&png(1, 2, 16, 0, &[], &[vec![0xff, 0x00], vec![0x80, 0x00]])).unwrap();
        assert_eq!(img.data, [255, 255, 255, 255, 128, 128, 128, 255]);
        let key = vec![0, 1, 0, 2, 0, 3];
        let img = load_png(&png(2, 1, 8, 2, &[(b"tRNS", key)], &[vec![1, 2, 3, 9, 9, 9]])).unwrap();
        assert_eq!(img.data, [1, 2, 3, 0, 9, 9, 9, 255]);
    }

    #[test]
    fn filters_undo() {
        // sub filter: each byte adds the one a pixel to the left
        let raw = vec![1u8, 10, 10, 10, 10, 1, 1, 1, 1];
        let mut out = SIGNATURE.to_vec();
        let mut ihdr = 2u32.to_be_bytes().to_vec();
        ihdr.extend_from_slice(&1u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        for (kind, data) in [(b"IHDR", ihdr), (b"IDAT", miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6))] {
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            out.extend_from_slice(kind);
            out.extend_from_slice(&data);
            out.extend_from_slice(&[0; 4]);
        }
        let img = load_png(&out).unwrap();
        assert_eq!(img.data, [10, 10, 10, 10, 11, 11, 11, 11]);
        assert_eq!(paeth(10, 20, 15), 15);
    }

    #[test]
    fn interlaced_matches_plain() {
        // 3x3 grey 8-bit: Adam7 passes 1, 2 (empty), 3 (empty), 4, 5, 6, 7
        let px: Vec<u8> = (0..9).map(|i| i * 20).collect();
        let at = |x: usize, y: usize| px[y * 3 + x];
        let mut raw = Vec::new();
        for &(x0, y0, dx, dy) in &ADAM7 {
            let (pw, ph) = ((3 + dx - 1 - x0) / dx, (3 + dy - 1 - y0) / dy);
            if x0 >= 3 || y0 >= 3 || pw == 0 || ph == 0 {
                continue;
            }
            for r in 0..ph {
                raw.push(0);
                raw.extend((0..pw).map(|c| at(x0 + c * dx, y0 + r * dy)));
            }
        }
        let mut ihdr = 3u32.to_be_bytes().to_vec();
        ihdr.extend_from_slice(&3u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 0, 0, 0, 1]);
        let mut out = SIGNATURE.to_vec();
        for (kind, data) in [(b"IHDR", ihdr), (b"IDAT", miniz_oxide::deflate::compress_to_vec_zlib(&raw, 6))] {
            out.extend_from_slice(&(data.len() as u32).to_be_bytes());
            out.extend_from_slice(kind);
            out.extend_from_slice(&data);
            out.extend_from_slice(&[0; 4]);
        }
        let img = load_png(&out).unwrap();
        let grey: Vec<u8> = img.data.chunks(4).map(|p| p[0]).collect();
        assert_eq!(grey, px);
    }

    /// OpenArena's PNG icons (skips without the OpenArena data).
    #[test]
    fn openarena_icons() {
        let pak = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../OpenArena/baseoa/pak0.pk3");
        let Ok(zip) = q3_common::fs::pk3::ZipArchive::open(&pak) else { return };
        let pngs: Vec<_> = zip.entries().iter().filter(|e| e.name.ends_with(".png")).collect();
        assert!(!pngs.is_empty());
        for e in pngs {
            let img = load_png(&zip.read(e).unwrap()).unwrap_or_else(|| panic!("{}", e.name));
            assert_eq!((img.width, img.height), (64, 64), "{}", e.name);
            let alpha: Vec<u8> = img.data.chunks(4).map(|p| p[3]).collect();
            assert!(alpha.contains(&0) && alpha.contains(&255), "{}", e.name);
        }
    }

    #[test]
    fn rejects_garbage() {
        assert!(load_png(b"not a png").is_none());
        assert!(load_png(&SIGNATURE).is_none());
    }
}
