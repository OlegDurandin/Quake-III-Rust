//! JPEG loading with the retail baseq3 IDCT and chroma upsampler, plus a
//! general decoder for additional formats. Baseline JPEG encoding for screenshots.

mod retail;

use q3_common::drop_error;
use q3_common::error::Q3Result;

use crate::tr_image::RawImage;

/// `LoadJPG`: decodes a .jpg file to RGBA (alpha 255).
///
/// The Q3 libjpeg was patched to output 4 bytes per pixel; here the
/// decoder's RGB, greyscale or CMYK output is expanded to RGBA. ioq3 fix:
/// corrupt or unsupported files are `ERR_DROP` errors (the 1.32 libjpeg
/// error handler exited the program).
pub fn load_jpg(name: &str, buf: &[u8]) -> Q3Result<RawImage> {
    if let Some(texture) = retail::decode(buf) {
        return Ok(texture);
    }
    let mut decoder = jpeg_decoder::Decoder::new(buf);
    let pixels = match decoder.decode() {
        Ok(p) => p,
        Err(e) => drop_error!("LoadJPG: {name}: {e}"),
    };
    let Some(info) = decoder.info() else {
        drop_error!("LoadJPG: {name}: no image information");
    };
    let (w, h) = (info.width as usize, info.height as usize);
    if w == 0 || h == 0 {
        drop_error!("LoadJPG: {name} has an invalid image size");
    }
    let mut data = Vec::with_capacity(w * h * 4);
    match info.pixel_format {
        jpeg_decoder::PixelFormat::RGB24 => {
            for p in pixels.as_chunks::<3>().0.iter().take(w * h) {
                data.extend_from_slice(&[p[0], p[1], p[2], 255]);
            }
        }
        jpeg_decoder::PixelFormat::L8 => {
            for &l in pixels.iter().take(w * h) {
                data.extend_from_slice(&[l, l, l, 255]);
            }
        }
        jpeg_decoder::PixelFormat::CMYK32 => {
            for p in pixels.as_chunks::<4>().0.iter().take(w * h) {
                let k = 255 - p[3] as u32;
                let c = |v: u8| ((255 - v as u32) * k / 255) as u8;
                data.extend_from_slice(&[c(p[0]), c(p[1]), c(p[2]), 255]);
            }
        }
        jpeg_decoder::PixelFormat::L16 => {
            drop_error!("LoadJPG: {name}: 16 bit greyscale is not supported")
        }
    }
    if data.len() != w * h * 4 {
        drop_error!("LoadJPG: {name}: truncated image data");
    }
    Ok(RawImage { data, width: w as i32, height: h as i32 })
}

/// `SaveJPG`: encodes `width * height` pixels (bottom-up rows, as
/// `glReadPixels` returns them, like C) with `quality` 0..=100. The caller
/// writes the file (`ri.FS_WriteFile`).
///
/// `rgb` holds 3 (RGB) or, like the C caller's `GL_RGBA` buffer, 4 (RGBA,
/// alpha ignored) bytes per pixel; the stride is taken from its length.
/// The output is a baseline JFIF with libjpeg's default (quality-scaled)
/// quantization tables and standard Huffman tables, but without chroma
/// subsampling (4:4:4), so the bytes differ from libjpeg's 4:2:0 output.
pub fn save_jpg(quality: i32, width: i32, height: i32, rgb: &[u8]) -> Vec<u8> {
    let (w, h) = (width.max(0) as usize, height.max(0) as usize);
    let comps = if w * h > 0 && rgb.len() >= w * h * 4 { 4 } else { 3 };
    let pixel = |x: usize, y: usize| -> [f32; 3] {
        // top-down output row y is input row h - 1 - y
        let o = ((h - 1 - y) * w + x) * comps;
        match rgb.get(o..o + 3) {
            Some(p) => [p[0] as f32, p[1] as f32, p[2] as f32],
            None => [0.0; 3],
        }
    };
    jpeg_encode(quality, w, h, &pixel)
}

// ---------------------------------------------------------------------------
// baseline JPEG encoder
// ---------------------------------------------------------------------------

/// The zigzag order: `ZIGZAG[i]` is the natural (row-major) index of the
/// i-th coefficient.
const ZIGZAG: [usize; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27,
    20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58,
    59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

/// The JPEG standard (Annex K) luminance quantization table, natural order.
const STD_LUMINANCE_QUANT: [u32; 64] = [
    16, 11, 10, 16, 24, 40, 51, 61, 12, 12, 14, 19, 26, 58, 60, 55, 14, 13, 16, 24, 40, 57, 69,
    56, 14, 17, 22, 29, 51, 87, 80, 62, 18, 22, 37, 56, 68, 109, 103, 77, 24, 35, 55, 64, 81, 104,
    113, 92, 49, 64, 78, 87, 103, 121, 120, 101, 72, 92, 95, 98, 112, 100, 103, 99,
];

/// The Annex K chrominance quantization table, natural order.
const STD_CHROMINANCE_QUANT: [u32; 64] = [
    17, 18, 24, 47, 99, 99, 99, 99, 18, 21, 26, 66, 99, 99, 99, 99, 24, 26, 56, 99, 99, 99, 99, 99,
    47, 66, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
    99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99, 99,
];

// Annex K.3 Huffman tables: code counts per length 1..=16, then symbols.
const DC_LUM_BITS: [u8; 16] = [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0];
const DC_LUM_VALS: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
const DC_CHR_BITS: [u8; 16] = [0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0];
const DC_CHR_VALS: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
const AC_LUM_BITS: [u8; 16] = [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7d];
const AC_LUM_VALS: [u8; 162] = [
    0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07,
    0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08, 0x23, 0x42, 0xb1, 0xc1, 0x15, 0x52, 0xd1, 0xf0,
    0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x25, 0x26, 0x27, 0x28,
    0x29, 0x2a, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49,
    0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69,
    0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89,
    0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7,
    0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5,
    0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2,
    0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8,
    0xf9, 0xfa,
];
const AC_CHR_BITS: [u8; 16] = [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77];
const AC_CHR_VALS: [u8; 162] = [
    0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71,
    0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xa1, 0xb1, 0xc1, 0x09, 0x23, 0x33, 0x52, 0xf0,
    0x15, 0x62, 0x72, 0xd1, 0x0a, 0x16, 0x24, 0x34, 0xe1, 0x25, 0xf1, 0x17, 0x18, 0x19, 0x1a, 0x26,
    0x27, 0x28, 0x29, 0x2a, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48,
    0x49, 0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68,
    0x69, 0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x82, 0x83, 0x84, 0x85, 0x86, 0x87,
    0x88, 0x89, 0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5,
    0xa6, 0xa7, 0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3,
    0xc4, 0xc5, 0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda,
    0xe2, 0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8,
    0xf9, 0xfa,
];

/// A Huffman table as `(code, length)` per symbol.
struct HuffTable {
    codes: [(u16, u8); 256],
}

impl HuffTable {
    /// Builds the canonical codes from the code-length counts (Annex C).
    fn new(bits: &[u8; 16], vals: &[u8]) -> HuffTable {
        let mut codes = [(0u16, 0u8); 256];
        let mut code = 0u16;
        let mut k = 0;
        for (len, &n) in bits.iter().enumerate() {
            for _ in 0..n {
                codes[vals[k] as usize] = (code, len as u8 + 1);
                code += 1;
                k += 1;
            }
            code <<= 1;
        }
        HuffTable { codes }
    }
}

/// Writes entropy-coded bits with 0xff byte stuffing.
struct BitWriter {
    out: Vec<u8>,
    acc: u32,
    nbits: u32,
}

impl BitWriter {
    fn put(&mut self, code: u32, len: u32) {
        if len == 0 {
            return;
        }
        self.acc = (self.acc << len) | (code & ((1 << len) - 1));
        self.nbits += len;
        while self.nbits >= 8 {
            let b = (self.acc >> (self.nbits - 8)) as u8;
            self.out.push(b);
            if b == 0xff {
                self.out.push(0);
            }
            self.nbits -= 8;
        }
        self.acc &= (1 << self.nbits) - 1;
    }

    /// Pads the last byte with 1 bits.
    fn flush(&mut self) {
        if self.nbits > 0 {
            let pad = 8 - self.nbits;
            self.put((1 << pad) - 1, pad);
        }
    }
}

/// `jpeg_quality_scaling` + `jpeg_add_quant_table` with `force_baseline`.
fn scaled_quant_table(base: &[u32; 64], quality: i32) -> [u16; 64] {
    let q = quality.clamp(1, 100);
    let scale = if q < 50 { 5000 / q } else { 200 - q * 2 };
    let mut t = [0u16; 64];
    for (o, &b) in t.iter_mut().zip(base) {
        let v = ((b as i64 * scale as i64 + 50) / 100).clamp(1, 255);
        *o = v as u16;
    }
    t
}

/// Number of bits of the magnitude category of `v`, and its code bits.
fn magnitude(v: i32) -> (u32, u32) {
    let a = v.unsigned_abs();
    let size = 32 - a.leading_zeros();
    let bits = if v < 0 { (v - 1) as u32 } else { v as u32 };
    (size, bits & ((1u32 << size) - 1))
}

/// Forward DCT of one 8x8 block (level shifted), quantized in zigzag order.
fn fdct_quantize(block: &[f32; 64], quant: &[u16; 64], cos: &[[f32; 8]; 8]) -> [i32; 64] {
    let mut tmp = [0f32; 64];
    // rows
    for y in 0..8 {
        for u in 0..8 {
            let mut s = 0.0;
            for x in 0..8 {
                s += block[y * 8 + x] * cos[u][x];
            }
            tmp[y * 8 + u] = s;
        }
    }
    let mut out = [0i32; 64];
    // columns, then quantize
    for (v, cos_v) in cos.iter().enumerate() {
        for u in 0..8 {
            let mut s = 0.0;
            for (y, c) in cos_v.iter().enumerate() {
                s += tmp[y * 8 + u] * c;
            }
            let natural = v * 8 + u;
            out[natural] = (s / quant[natural] as f32).round() as i32;
        }
    }
    let mut zz = [0i32; 64];
    for (i, &n) in ZIGZAG.iter().enumerate() {
        zz[i] = out[n];
    }
    zz
}

/// Huffman-codes one quantized block.
fn encode_block(bw: &mut BitWriter, zz: &[i32; 64], prev_dc: &mut i32, dc: &HuffTable, ac: &HuffTable) {
    let diff = zz[0] - *prev_dc;
    *prev_dc = zz[0];
    let (size, bits) = magnitude(diff);
    let (code, len) = dc.codes[size as usize];
    bw.put(code as u32, len as u32);
    bw.put(bits, size);

    let mut run = 0;
    for &c in &zz[1..] {
        if c == 0 {
            run += 1;
            continue;
        }
        while run > 15 {
            let (code, len) = ac.codes[0xf0];
            bw.put(code as u32, len as u32);
            run -= 16;
        }
        let (size, bits) = magnitude(c);
        let (code, len) = ac.codes[(run << 4 | size) as usize];
        bw.put(code as u32, len as u32);
        bw.put(bits, size);
        run = 0;
    }
    if run > 0 {
        let (code, len) = ac.codes[0x00];
        bw.put(code as u32, len as u32);
    }
}

fn marker_segment(out: &mut Vec<u8>, marker: u8, payload: &[u8]) {
    out.extend_from_slice(&[0xff, marker]);
    out.extend_from_slice(&((payload.len() + 2) as u16).to_be_bytes());
    out.extend_from_slice(payload);
}

/// Encodes a top-down image given by `pixel(x, y) -> [r, g, b]` as a
/// baseline 4:4:4 YCbCr JFIF.
fn jpeg_encode(quality: i32, w: usize, h: usize, pixel: &dyn Fn(usize, usize) -> [f32; 3]) -> Vec<u8> {
    let qlum = scaled_quant_table(&STD_LUMINANCE_QUANT, quality);
    let qchr = scaled_quant_table(&STD_CHROMINANCE_QUANT, quality);

    let mut out = Vec::new();
    out.extend_from_slice(&[0xff, 0xd8]); // SOI
    marker_segment(&mut out, 0xe0, &[b'J', b'F', b'I', b'F', 0, 1, 1, 0, 0, 1, 0, 1, 0, 0]);
    for (id, q) in [(0u8, &qlum), (1u8, &qchr)] {
        let mut p = vec![id];
        p.extend(ZIGZAG.iter().map(|&n| q[n] as u8));
        marker_segment(&mut out, 0xdb, &p);
    }
    let mut sof = vec![8];
    sof.extend_from_slice(&(h as u16).to_be_bytes());
    sof.extend_from_slice(&(w as u16).to_be_bytes());
    sof.extend_from_slice(&[3, 1, 0x11, 0, 2, 0x11, 1, 3, 0x11, 1]);
    marker_segment(&mut out, 0xc0, &sof);
    for (class_id, bits, vals) in [
        (0x00u8, &DC_LUM_BITS, &DC_LUM_VALS[..]),
        (0x10, &AC_LUM_BITS, &AC_LUM_VALS[..]),
        (0x01, &DC_CHR_BITS, &DC_CHR_VALS[..]),
        (0x11, &AC_CHR_BITS, &AC_CHR_VALS[..]),
    ] {
        let mut p = vec![class_id];
        p.extend_from_slice(bits);
        p.extend_from_slice(vals);
        marker_segment(&mut out, 0xc4, &p);
    }
    marker_segment(&mut out, 0xda, &[3, 1, 0x00, 2, 0x11, 3, 0x11, 0, 63, 0]);

    let dc_lum = HuffTable::new(&DC_LUM_BITS, &DC_LUM_VALS);
    let ac_lum = HuffTable::new(&AC_LUM_BITS, &AC_LUM_VALS);
    let dc_chr = HuffTable::new(&DC_CHR_BITS, &DC_CHR_VALS);
    let ac_chr = HuffTable::new(&AC_CHR_BITS, &AC_CHR_VALS);

    // DCT basis with the 1/4 C(u) C(v) normalization folded in
    let mut cos = [[0f32; 8]; 8];
    for (u, row) in cos.iter_mut().enumerate() {
        let cu = if u == 0 { std::f32::consts::FRAC_1_SQRT_2 } else { 1.0 };
        for (x, c) in row.iter_mut().enumerate() {
            *c = 0.5 * cu * (((2 * x + 1) as f32 * u as f32 * std::f32::consts::PI) / 16.0).cos();
        }
    }

    let mut bw = BitWriter { out, acc: 0, nbits: 0 };
    let mut prev = [0i32; 3];
    for by in (0..h).step_by(8) {
        for bx in (0..w).step_by(8) {
            let mut blocks = [[0f32; 64]; 3];
            for y in 0..8 {
                for x in 0..8 {
                    // replicate the edge pixels into partial blocks
                    let [r, g, b] = pixel((bx + x).min(w - 1), (by + y).min(h - 1));
                    let i = y * 8 + x;
                    blocks[0][i] = 0.299 * r + 0.587 * g + 0.114 * b - 128.0;
                    blocks[1][i] = -0.168_736 * r - 0.331_264 * g + 0.5 * b;
                    blocks[2][i] = 0.5 * r - 0.418_688 * g - 0.081_312 * b;
                }
            }
            for c in 0..3 {
                let (q, dc, ac) = if c == 0 { (&qlum, &dc_lum, &ac_lum) } else { (&qchr, &dc_chr, &ac_chr) };
                let zz = fdct_quantize(&blocks[c], q, &cos);
                encode_block(&mut bw, &zz, &mut prev[c], dc, ac);
            }
        }
    }
    bw.flush();
    let mut out = bw.out;
    out.extend_from_slice(&[0xff, 0xd9]); // EOI
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_then_load_round_trips() {
        let (w, h) = (37usize, 21usize);
        let mut rgba = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let o = (y * w + x) * 4;
                rgba[o] = (x * 255 / w) as u8;
                rgba[o + 1] = (y * 255 / h) as u8;
                rgba[o + 2] = 128;
                rgba[o + 3] = 7;
            }
        }
        let jpg = save_jpg(95, w as i32, h as i32, &rgba);
        let img = load_jpg("t.jpg", &jpg).unwrap();
        assert_eq!((img.width, img.height), (w as i32, h as i32));
        // rows come back top-down: output row 0 is input row h - 1
        let mut err = 0u64;
        for y in 0..h {
            for x in 0..w {
                let i = ((h - 1 - y) * w + x) * 4;
                let o = (y * w + x) * 4;
                assert_eq!(img.data[o + 3], 255);
                for c in 0..3 {
                    err += (img.data[o + c] as i64 - rgba[i + c] as i64).unsigned_abs();
                }
            }
        }
        let mean = err as f64 / (w * h * 3) as f64;
        assert!(mean < 3.0, "mean error {mean}");

        // RGB input, low quality still decodes
        let rgb: Vec<u8> = rgba.chunks(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        let jpg = save_jpg(10, w as i32, h as i32, &rgb);
        assert!(load_jpg("t.jpg", &jpg).is_ok());
        assert!(load_jpg("t.jpg", &jpg[..20]).is_err());
    }
}
