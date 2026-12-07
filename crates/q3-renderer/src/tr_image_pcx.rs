//! PCX loader (`LoadPCX`, `LoadPCX32` of tr_image.c, with the bounds
//! checks of ioq3's `tr_image_pcx.c`). Group A.

use q3_shared::{com_dprintf, com_printf};

use crate::tr_image::RawImage;

/// `sizeof(pcx_t)` up to `data`.
const PCX_HEADER_SIZE: usize = 128;

/// `LoadPCX`: 8 bit pixels and the 768-byte palette; `None` if the file
/// is bad (C prints a warning and returns NULL).
///
/// ioq3 fixes: the header, the RLE data and the palette are checked
/// against the file size, and the pixels are decoded into exactly
/// `width * height` bytes (1.32 could overrun on a run that crosses the
/// end of a row). ioq3 also requires the 0x0c palette marker and one
/// colour plane, as every valid 8 bit PCX has.
pub fn load_pcx(name: &str, buf: &[u8]) -> Option<(Vec<u8>, [u8; 768], i32, i32)> {
    if buf.len() < PCX_HEADER_SIZE {
        com_printf!("PCX truncated: {name}\n");
        return None;
    }
    let manufacturer = buf[0];
    let version = buf[1];
    let encoding = buf[2];
    let bits_per_pixel = buf[3];
    let xmax = u16::from_le_bytes([buf[8], buf[9]]) as usize;
    let ymax = u16::from_le_bytes([buf[10], buf[11]]) as usize;
    let color_planes = buf[65];
    let (w, h) = (xmax + 1, ymax + 1);

    if manufacturer != 0x0a
        || version != 5
        || encoding != 1
        || color_planes != 1
        || bits_per_pixel != 8
        || xmax >= 1024
        || ymax >= 1024
    {
        com_printf!("Bad pcx file {name} ({w} x {h}) ({xmax} x {ymax})\n");
        return None;
    }

    let size = w * h;
    let mut pic = Vec::with_capacity(size);
    let mut p = PCX_HEADER_SIZE;
    // FIXME (as in C): bytes_per_line is ignored
    while pic.len() < size {
        let Some(&b) = buf.get(p) else { break };
        p += 1;
        let (data, run) = if b & 0xc0 == 0xc0 {
            let Some(&d) = buf.get(p) else { break };
            p += 1;
            (d, (b & 0x3f) as usize)
        } else {
            (b, 1)
        };
        let n = run.min(size - pic.len());
        pic.extend(std::iter::repeat_n(data, n));
    }
    if pic.len() < size {
        com_dprintf!("PCX file {name} was malformed\n");
        return None;
    }

    if buf.len() < PCX_HEADER_SIZE + 769 || p > buf.len() - 769 || buf[buf.len() - 769] != 0x0c {
        com_printf!("PCX missing palette: {name}\n");
        return None;
    }
    let mut palette = [0u8; 768];
    palette.copy_from_slice(&buf[buf.len() - 768..]);
    Some((pic, palette, w as i32, h as i32))
}

/// `LoadPCX32`: the PCX expanded to RGBA through its palette.
pub fn load_pcx32(name: &str, buf: &[u8]) -> Option<RawImage> {
    let (pic8, palette, width, height) = load_pcx(name, buf)?;
    let mut data = Vec::with_capacity(pic8.len() * 4);
    for &p in &pic8 {
        let p = p as usize * 3;
        data.extend_from_slice(&[palette[p], palette[p + 1], palette[p + 2], 255]);
    }
    Some(RawImage { data, width, height })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pcx(w: u16, h: u16, rle: &[u8]) -> Vec<u8> {
        let mut v = vec![0u8; PCX_HEADER_SIZE];
        v[0] = 0x0a;
        v[1] = 5;
        v[2] = 1;
        v[3] = 8;
        v[8..10].copy_from_slice(&(w - 1).to_le_bytes());
        v[10..12].copy_from_slice(&(h - 1).to_le_bytes());
        v[65] = 1;
        v.extend_from_slice(rle);
        v.push(0x0c);
        let mut pal = vec![0u8; 768];
        pal[3..6].copy_from_slice(&[1, 2, 3]);
        v.extend_from_slice(&pal);
        v
    }

    #[test]
    fn decodes_runs_and_palette() {
        // a run of 3 ones, then a literal 0
        let img = load_pcx32("t", &pcx(2, 2, &[0xc3, 1, 0])).unwrap();
        assert_eq!((img.width, img.height), (2, 2));
        assert_eq!(&img.data[0..4], &[1, 2, 3, 255]);
        assert_eq!(&img.data[12..16], &[0, 0, 0, 255]);
        // too little data
        assert!(load_pcx("t", &pcx(4, 4, &[0xc3, 1])[..PCX_HEADER_SIZE + 2]).is_none());
        let mut bad = pcx(2, 2, &[0xc3, 1, 0]);
        bad[1] = 3;
        assert!(load_pcx("t", &bad).is_none());
    }
}
