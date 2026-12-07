//! Fonts: the prebuilt `fonts/fontImage_<size>.dat` glyph tables (no
//! FreeType, as in the retail build). Port of `tr_font.c`. Group E.

use q3_client::refapi::{FontInfo, GLYPHS_PER_FONT, GlyphInfo};
use q3_common::common::Common;
use q3_common::error::Q3Result;
use q3_shared::{MAX_QPATH, com_printf, latin1};

use crate::TrRenderer;
use crate::qfiles::{le_f32, le_i32};

/// `MAX_FONTS`.
pub const MAX_FONTS: usize = 6;

/// `sizeof(glyphInfo_t)` in the file.
const GLYPH_INFO_SIZE: usize = 80;
/// `sizeof(fontInfo_t)`: the size a `.dat` file must have.
pub const FONT_INFO_SIZE: usize = GLYPHS_PER_FONT * GLYPH_INFO_SIZE + 4 + MAX_QPATH;

/// The statics of tr_font.c.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FontModState {
    /// `registeredFont[]` (`registeredFontCount` is the length).
    pub registered: Vec<FontInfo>,
}

/// Parses a `fontImage_*.dat` file (`readInt` / `readFloat`): the glyph
/// table as the C struct, little-endian. `None` if the size is wrong.
/// `name` is set to `name` (as `RE_RegisterFont` does); the glyph handles
/// are the file's (stale) values until registered.
///
/// ioq3 fix: each glyph's shader name is NUL terminated (`Q_strncpyz`).
pub fn r_parse_font_dat(buf: &[u8], name: &str) -> Option<FontInfo> {
    if buf.len() != FONT_INFO_SIZE {
        return None;
    }
    let mut font = FontInfo::default();
    for (gi, g) in font.glyphs.iter_mut().enumerate() {
        let base = gi * GLYPH_INFO_SIZE;
        let int = |k: usize| le_i32(buf, base + k * 4).unwrap();
        let float = |k: usize| le_f32(buf, base + k * 4).unwrap();
        *g = GlyphInfo {
            height: int(0),
            top: int(1),
            bottom: int(2),
            pitch: int(3),
            x_skip: int(4),
            image_width: int(5),
            image_height: int(6),
            s: float(7),
            t: float(8),
            s2: float(9),
            t2: float(10),
            glyph: int(11),
            shader_name: [0; 32],
        };
        let src = &buf[base + 48..base + 80];
        let n = src.iter().position(|&b| b == 0).unwrap_or(31).min(31);
        g.shader_name[..n].copy_from_slice(&src[..n]);
    }
    font.glyph_scale = le_f32(buf, GLYPHS_PER_FONT * GLYPH_INFO_SIZE).unwrap();
    latin1::encode_into(name, &mut font.name);
    Some(font)
}

impl TrRenderer {
    /// `RE_RegisterFont`: loads `fonts/fontImage_<point_size>.dat` (and
    /// registers its glyph shaders); cached by name. Without the file (or
    /// with [`MAX_FONTS`] registered) the font is all zeros, as C leaves the
    /// caller's struct untouched.
    ///
    /// ioq3 fixes: glyph 255 gets its shader registered too (1.32 stops at
    /// 254 and keeps the file's stale handle); the shader names are NUL
    /// terminated.
    pub fn re_register_font(
        &mut self,
        com: &mut Common,
        font_name: &str,
        point_size: i32,
    ) -> Q3Result<FontInfo> {
        let _ = font_name; // only used by the FreeType path
        let point_size = if point_size <= 0 { 12 } else { point_size };

        // make sure the render thread is stopped
        self.r_sync_render_thread(com)?;

        if self.fonts.registered.len() >= MAX_FONTS {
            com_printf!("RE_RegisterFont: Too many fonts registered already.\n");
            return Ok(FontInfo::default());
        }

        let name = format!("fonts/fontImage_{}.dat", point_size);
        for f in &self.fonts.registered {
            if latin1::decode_cstr(&f.name).eq_ignore_ascii_case(&name) {
                return Ok(*f);
            }
        }

        if let Some(mut font) = com
            .fs
            .read_file(&name)
            .and_then(|b| r_parse_font_dat(&b, &name))
        {
            for g in font.glyphs.iter_mut() {
                let shader_name = latin1::decode_cstr(&g.shader_name);
                g.glyph = self.re_register_shader_no_mip(com, &shader_name)?;
            }
            self.fonts.registered.push(font);
            return Ok(font);
        }

        com_printf!("RE_RegisterFont: FreeType code not available\n");
        Ok(FontInfo::default())
    }

    /// `R_InitFreeType`: forgets the registered fonts.
    pub fn r_init_free_type(&mut self) {
        self.fonts.registered.clear();
    }

    /// `R_DoneFreeType`: forgets the registered fonts.
    pub fn r_done_free_type(&mut self) {
        self.fonts.registered.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_dat() {
        assert_eq!(FONT_INFO_SIZE, size_of::<FontInfo>());
        let mut buf = vec![0u8; FONT_INFO_SIZE];
        let g = 65 * GLYPH_INFO_SIZE;
        buf[g..g + 4].copy_from_slice(&16i32.to_le_bytes());
        buf[g + 28..g + 32].copy_from_slice(&0.5f32.to_le_bytes());
        buf[g + 44..g + 48].copy_from_slice(&1234i32.to_le_bytes());
        // a 32 byte shader name without a NUL
        buf[g + 48..g + 80].copy_from_slice(&[b'x'; 32]);
        let scale = GLYPHS_PER_FONT * GLYPH_INFO_SIZE;
        buf[scale..scale + 4].copy_from_slice(&0.25f32.to_le_bytes());

        let f = r_parse_font_dat(&buf, "fonts/fontImage_12.dat").unwrap();
        let a = &f.glyphs[65];
        assert_eq!((a.height, a.s, a.glyph), (16, 0.5, 1234));
        assert_eq!(&a.shader_name[..31], &[b'x'; 31]);
        assert_eq!(a.shader_name[31], 0);
        assert_eq!(f.glyph_scale, 0.25);
        assert_eq!(latin1::decode_cstr(&f.name), "fonts/fontImage_12.dat");
        assert!(r_parse_font_dat(&buf[1..], "x").is_none());
    }
}
