//! The sequential, interleaved YCbCr path used by the baseq3 JPEGs.
//! Other encodings use the general decoder. The floating-point transform and
//! upsampler follow the Independent JPEG Group implementation shipped with Q3.
//! Based on IJG software, copyright (C) 1991-1996 Thomas G. Lane.
use super::{RawImage, ZIGZAG};

struct Bits<'a> {
    input: &'a [u8],
    buffer: u32,
    left: u8,
}

impl Bits<'_> {
    #[inline]
    fn fill(&mut self, n: u8) -> Option<()> {
        while self.left < n {
            let (&byte, rest) = self.input.split_first()?;
            self.input = if byte == 255 { rest.strip_prefix(&[0])? } else { rest };
            self.buffer = (self.buffer << 8) | u32::from(byte);
            self.left += 8;
        }
        Some(())
    }

    #[inline]
    fn take(&mut self, n: u8) -> Option<i32> {
        self.fill(n)?;
        self.left -= n;
        Some(((self.buffer >> self.left) & ((1 << n) - 1)) as i32)
    }

    /// `HUFF_EXTEND`.
    fn signed(&mut self, n: u8) -> Option<i32> {
        if n == 0 {
            return Some(0);
        }
        let v = self.take(n)?;
        Some(if v < 1 << (n - 1) {
            v + 1 - (1 << n)
        } else {
            v
        })
    }
}

struct Huffman<'a> {
    counts: &'a [u8],
    symbols: &'a [u8],
    short: [(u8, u8); 256],
}

impl<'a> Huffman<'a> {
    /// `jpeg_make_d_derived_tbl`: fill the eight-bit lookahead table.
    fn new(counts: &'a [u8], symbols: &'a [u8]) -> Self {
        let mut short = [(0, 0); 256];
        let mut start = 0;
        let mut cursor = 0;
        for (i, &count) in counts.iter().take(8).enumerate() {
            let repeats = 128 >> i;
            for &symbol in &symbols[start..start + usize::from(count)] {
                let Some(entries) = short.get_mut(cursor..cursor + repeats) else {
                    return Self { counts, symbols, short: [(0, 0); 256] };
                };
                entries.fill(((i + 1) as u8, symbol));
                cursor += repeats;
            }
            start += usize::from(count);
        }
        Self { counts, symbols, short }
    }

    /// `jpeg_huff_decode`: decode a canonical Huffman code, MSB first.
    fn symbol(&self, bits: &mut Bits<'_>) -> Option<u8> {
        if bits.fill(8).is_some() {
            let index = (bits.buffer >> (bits.left - 8)) as u8;
            let (len, symbol) = self.short[usize::from(index)];
            if len != 0 {
                bits.left -= len;
                return Some(symbol);
            }
        }
        let mut code = 0;
        let mut start = 0;
        for &count in self.counts {
            code = 2 * code + bits.take(1)?;
            if code < i32::from(count) {
                return self.symbols.get(start + code as usize).copied();
            }
            code -= i32::from(count);
            start += usize::from(count);
        }
        None
    }
}

/// `start_pass` (jddctmgr.c), JDCT_FLOAT multiplier table.
fn multipliers(table: &[u8]) -> [f32; 64] {
    const AAN: [f64; 8] = [
        1.,
        1.387039845,
        1.306562965,
        1.175875602,
        1.,
        0.785694958,
        0.541196100,
        0.275899379,
    ];
    let mut out = [0.; 64];
    for (&index, &q) in ZIGZAG.iter().zip(table) {
        out[index] = (f64::from(q) * AAN[index / 8] * AAN[index % 8]) as f32;
    }
    out
}

/// `jpeg_idct_float` (jidctflt.c). Each pass applies the same eight-point
/// butterfly. The arm64 C compiler contracts the products and additions.
fn jpeg_idct_float(block: &[f32; 64], dst: &mut [u8], stride: usize) {
    fn pass(v: [f32; 8]) -> [f32; 8] {
        let a = v[0] + v[4];
        let b = v[0] - v[4];
        let c = v[2] + v[6];
        let d = (v[2] - v[6]).mul_add(std::f32::consts::SQRT_2, -c);
        let (p, q, r, s) = (a + c, b + d, b - d, a - c);
        let (z13, z10, z11, z12) = (v[5] + v[3], v[5] - v[3], v[1] + v[7], v[1] - v[7]);
        let t7 = z11 + z13;
        let t11 = (z11 - z13) * std::f32::consts::SQRT_2;
        let z5 = (z10 + z12) * 1.847759065;
        let t10 = z12.mul_add(1.082392200, -z5);
        let t12 = z10.mul_add(-2.613125930, z5);
        let t6 = t12 - t7;
        let t5 = t11 - t6;
        let t4 = t10 + t5;
        [
            p + t7,
            q + t6,
            r + t5,
            s - t4,
            s + t4,
            r - t5,
            q - t6,
            p - t7,
        ]
    }
    let mut workspace = [[0.; 8]; 8];
    for x in 0..8 {
        let column = pass(std::array::from_fn(|y| block[y * 8 + x]));
        for y in 0..8 {
            workspace[y][x] = column[y];
        }
    }
    for (y, row) in workspace.into_iter().enumerate() {
        for (x, value) in pass(row).into_iter().enumerate() {
            dst[y * stride + x] = (((value as i32 + 4) >> 3) + 128).clamp(0, 255) as u8;
        }
    }
}

/// `decode_mcu` (jdhuff.c), one sequential block.
fn decode_block(
    bits: &mut Bits<'_>,
    dc: &Huffman<'_>,
    ac: &Huffman<'_>,
    last: &mut i32,
    quant: &[f32; 64],
) -> Option<[f32; 64]> {
    let len = dc.symbol(bits)?;
    if len > 11 {
        return None;
    }
    *last = last.checked_add(bits.signed(len)?)?;
    let mut block = [0.; 64];
    block[0] = i16::try_from(*last).ok()? as f32 * quant[0];
    let mut k = 1;
    while k < 64 {
        let sym = ac.symbol(bits)?;
        if sym == 0 {
            break;
        }
        if sym == 0xf0 {
            k += 16;
            if k > 64 {
                return None;
            }
            continue;
        }
        let len = sym & 15;
        if !(1..=10).contains(&len) {
            return None;
        }
        k += usize::from(sym >> 4);
        let pos = *ZIGZAG.get(k)?;
        block[pos] = bits.signed(len)? as f32 * quant[pos];
        k += 1;
    }
    Some(block)
}

/// `h2v2_fancy_upsample` (jdsample.c), with edge replication.
fn chroma_row(plane: &[u8], stride: usize, height: usize, y: usize, out: &mut [u8]) {
    let width = out.len().div_ceil(2);
    let cy = y / 2;
    let ny = if y % 2 == 0 { cy.saturating_sub(1) } else { (cy + 1).min(height - 1) };
    let near = &plane[cy * stride..][..width];
    let far = &plane[ny * stride..][..width];
    let mut sums = near.iter().zip(far).map(|(&a, &b)| 3 * u16::from(a) + u16::from(b));
    let mut current = sums.next().unwrap();
    let mut prev = current;
    for dst in out.chunks_mut(2) {
        let next = sums.next().unwrap_or(current);
        dst[0] = ((3 * current + prev + 8) >> 4) as u8;
        if let Some(right) = dst.get_mut(1) {
            *right = ((3 * current + next + 7) >> 4) as u8;
        }
        prev = current;
        current = next;
    }
}

/// `ycc_rgb_convert` (jdcolor.c).
fn rgb(y: u8, cb: i32, cr: i32) -> [u8; 4] {
    let (b, r) = (cb - 128, cr - 128);
    let sample = |delta: i32| (i32::from(y) + ((delta + 32768) >> 16)).clamp(0, 255) as u8;
    [
        sample(91881 * r),
        sample(-22554 * b - 46802 * r),
        sample(116130 * b),
        255,
    ]
}

/// `jpeg_read_scanlines` for the baseq3 4:2:0 and 4:4:4 baseline scans. An unsupported
/// frame, scan layout or marker is handed to the general JPEG decoder.
pub(super) fn decode(mut input: &[u8]) -> Option<RawImage> {
    if input.split_off(..2)? != [0xff, 0xd8] {
        return None;
    }
    let mut quant: [Option<[f32; 64]>; 4] = [None; 4];
    let mut dc: [Huffman; 4] = std::array::from_fn(|_| Huffman::new(&[], &[]));
    let mut ac: [Huffman; 4] = std::array::from_fn(|_| Huffman::new(&[], &[]));
    let mut size = None;
    let mut restart_interval = 0;
    let mut q = [0; 3];
    loop {
        if *input.split_off_first()? != 255 {
            return None;
        }
        let marker = *input.split_off_first()?;
        let length = usize::from(u16::from_be_bytes(input.split_off(..2)?.try_into().ok()?));
        let mut segment = input.split_off(..length.checked_sub(2)?)?;
        match marker {
            0xdb => {
                while !segment.is_empty() {
                    let index = usize::from(*segment.split_off_first()?);
                    *quant.get_mut(index)? = Some(multipliers(segment.split_off(..64)?));
                }
            }
            0xc4 => {
                while !segment.is_empty() {
                    let id = *segment.split_off_first()?;
                    let counts = segment.split_off(..16)?;
                    let len: usize = counts.iter().map(|&n| usize::from(n)).sum();
                    if len > 256 {
                        return None;
                    }
                    let table = Huffman::new(counts, segment.split_off(..len)?);
                    let tables = match id >> 4 {
                        0 => &mut dc,
                        1 => &mut ac,
                        _ => return None,
                    };
                    *tables.get_mut(usize::from(id & 15))? = table;
                }
            }
            0xdd => {
                restart_interval = usize::from(u16::from_be_bytes(segment.try_into().ok()?));
            }
            0xc0 => {
                let &[8, hh, hl, wh, wl, 3, 1, sampling, y, 2, 0x11, b, 3, 0x11, r] = segment
                else {
                    return None;
                };
                let luma_side = match sampling {
                    0x11 => 1,
                    0x22 => 2,
                    _ => return None,
                };
                size = Some((
                    luma_side,
                    usize::from(u16::from_be_bytes([wh, wl])),
                    usize::from(u16::from_be_bytes([hh, hl])),
                ));
                q = [y, b, r];
            }
            0xda => {
                let &[3, 1, y, 2, b, 3, r, 0, 63, 0] = segment else {
                    return None;
                };
                let (luma_side, w, h) = size?;
                if w < 5 || h == 0 || w.checked_mul(h)? > 16 * 1024 * 1024 {
                    return None;
                }
                let mcu_width = 8 * luma_side;
                let (cols, rows) = (w.div_ceil(mcu_width), h.div_ceil(mcu_width));
                let stride = cols * mcu_width;
                let mut planes = [
                    vec![0; stride * rows * mcu_width],
                    vec![0; cols * rows * 64],
                    vec![0; cols * rows * 64],
                ];
                let mut bits = Bits {
                    input,
                    buffer: 0,
                    left: 0,
                };
                let mut last = [0; 3];
                for my in 0..rows {
                    for mx in 0..cols {
                        let mcu = my * cols + mx;
                        if restart_interval != 0 && mcu != 0 && mcu % restart_interval == 0 {
                            // process_restart (jdhuff.c) discards pad bits and resets DC predictors.
                            let marker = 0xd0 + ((mcu / restart_interval - 1) % 8) as u8;
                            if bits.input.split_off(..2)? != [0xff, marker] {
                                return None;
                            }
                            bits.left = 0;
                            last = [0; 3];
                        }
                        for (i, id) in [y, b, r].into_iter().enumerate() {
                            let side = if i == 0 { luma_side } else { 1 };
                            let pitch = cols * 8 * side;
                            for by in 0..side {
                                for bx in 0..side {
                                    let block = decode_block(
                                        &mut bits,
                                        dc.get(usize::from(id >> 4))?,
                                        ac.get(usize::from(id & 15))?,
                                        &mut last[i],
                                        quant.get(usize::from(q[i]))?.as_ref()?,
                                    )?;
                                    let at = (my * side + by) * 8 * pitch + (mx * side + bx) * 8;
                                    jpeg_idct_float(&block, &mut planes[i][at..], pitch);
                                }
                            }
                        }
                    }
                }
                if !bits.input.starts_with(&[255, 217]) {
                    return None;
                }
                let mut data = vec![0; w * h * 4];
                let mut cb = vec![0; w];
                let mut cr = vec![0; w];
                for (y, row) in data.chunks_exact_mut(w * 4).enumerate() {
                    let luminance = &planes[0][y * stride..][..w];
                    let (blue, red) = if luma_side == 1 {
                        (&planes[1][y * stride..][..w], &planes[2][y * stride..][..w])
                    } else {
                        chroma_row(&planes[1], stride / 2, h.div_ceil(2), y, &mut cb);
                        chroma_row(&planes[2], stride / 2, h.div_ceil(2), y, &mut cr);
                        (&cb[..], &cr[..])
                    };
                    for (((out, &lum), &b), &r) in row.as_chunks_mut::<4>().0.iter_mut().zip(luminance).zip(blue).zip(red) {
                        *out = rgb(lum, i32::from(b), i32::from(r));
                    }
                }
                return Some(RawImage {
                    width: w as i32,
                    height: h as i32,
                    data,
                });
            }
            0xee if segment.starts_with(b"Adobe") && segment.get(11) != Some(&1) => return None,
            0xe0..=0xef | 0xfe => {}
            _ => return None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use q3_common::fs::pk3::ZipArchive;

    #[test]
    fn retail_images_match_c_scanlines() {
        let base = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../Quake-III-Arena/build/baseq3");
        // RGBA bytes from the macOS reference's jpeg_read_scanlines + LoadJPG.
        for (archive, texture, dimensions, digest) in [
            (
                "pak0.pk3",
                "textures/base_ceiling/metceil1d.jpg",
                (64, 64),
                [
                    0x62, 0x5a, 0x35, 0x6c, 0x48, 0x73, 0x90, 0x06, 0x9b, 0x9d, 0x20, 0xce, 0xa1,
                    0x9e, 0x0d, 0xf2,
                ],
            ),
            // 4:4:4 scan with restart markers between MCU rows.
            (
                "pak6.pk3",
                "gfx/misc/lightning3new.jpg",
                (128, 64),
                [
                    0x8e, 0x0c, 0x45, 0xcd, 0x1b, 0x71, 0x97, 0x04, 0x75, 0x85, 0x60, 0x82, 0x9e,
                    0xe6, 0x36, 0x6b,
                ],
            ),
        ] {
            let path = base.join(archive);
            if !path.is_file() {
                continue;
            }
            let pak = ZipArchive::open(&path).unwrap();
            let data = pak.read(pak.find(texture).unwrap()).unwrap();
            let image = decode(&data).unwrap();
            assert_eq!((image.width, image.height), dimensions, "{texture}");
            assert_eq!(q3_common::md4::md4(&image.data), digest, "{texture}");
        }
    }
}
