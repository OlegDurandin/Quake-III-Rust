//! Fonts: the prebuilt `fonts/fontImage_<size>.dat` glyph tables (no
//! FreeType, as in the retail build). Port of `tr_font.c`. Group E.

use q3_client::refapi::FontInfo;
use q3_common::common::Common;
use q3_common::error::Q3Result;

use crate::TrRenderer;

/// `MAX_FONTS`.
pub const MAX_FONTS: usize = 6;

/// The statics of tr_font.c.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FontModState {
    /// `registeredFont[]` (`registeredFontCount` is the length).
    pub registered: Vec<FontInfo>,
}

impl TrRenderer {
    /// `RE_RegisterFont`: loads `fonts/fontImage_<point_size>.dat` (and
    /// registers its glyph shaders); cached by name.
    pub fn re_register_font(
        &mut self,
        com: &mut Common,
        font_name: &str,
        point_size: i32,
    ) -> Q3Result<FontInfo> {
        let _ = (com, font_name, point_size);
        todo!("RE_RegisterFont")
    }

    /// `R_InitFreeType`: forgets the registered fonts.
    pub fn r_init_free_type(&mut self) {
        todo!("R_InitFreeType")
    }

    /// `R_DoneFreeType`: forgets the registered fonts.
    pub fn r_done_free_type(&mut self) {
        todo!("R_DoneFreeType")
    }
}
