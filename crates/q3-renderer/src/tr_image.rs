//! Images, gamma, the fog table and skins. Port of `tr_image.c` (the
//! format loaders are in `tr_image_*`). Group A.

use q3_common::common::Common;
use q3_common::error::Q3Result;

use crate::{ImageIndex, Skin, TrRenderer};

/// `FILE_HASH_SIZE` of tr_image.c.
pub const IMAGE_FILE_HASH_SIZE: usize = 1024;

/// A decoded image: `width * height` RGBA pixels.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RawImage {
    pub data: Vec<u8>,
    pub width: i32,
    pub height: i32,
}

/// The statics of tr_image.c.
#[derive(Debug, Clone, PartialEq)]
pub struct ImageModState {
    /// `hashTable`: image indexes per name hash (C chains through
    /// `image_t.next`, newest first).
    pub hash_table: Vec<Vec<ImageIndex>>,
    pub gamma_table: [u8; 256],
    pub intensity_table: [u8; 256],
    /// `gl_filter_min`, set by `GL_TextureMode`.
    pub gl_filter_min: u32,
    /// `gl_filter_max`.
    pub gl_filter_max: u32,
}

impl Default for ImageModState {
    fn default() -> Self {
        ImageModState {
            hash_table: vec![Vec::new(); IMAGE_FILE_HASH_SIZE],
            gamma_table: [0; 256],
            intensity_table: [0; 256],
            gl_filter_min: crate::qgl::GL_LINEAR_MIPMAP_NEAREST,
            gl_filter_max: crate::qgl::GL_LINEAR,
        }
    }
}

impl TrRenderer {
    /// `GL_TextureMode`: applies `r_textureMode` to all mipmapped images.
    pub fn gl_texture_mode(&mut self, string: &str) {
        let _ = string;
        todo!("GL_TextureMode")
    }

    /// `R_SumOfUsedImages`: texels of the images used this frame.
    pub fn r_sum_of_used_images(&self) -> i32 {
        todo!("R_SumOfUsedImages")
    }

    /// `R_ImageList_f` (`imagelist`).
    pub fn r_image_list_f(&self) {
        todo!("R_ImageList_f")
    }

    /// `R_CreateImage`: uploads RGBA `pic` (`width * height`) as a new
    /// image. ERR_DROP if `name` is too long or there are too many images.
    #[allow(clippy::too_many_arguments)]
    pub fn r_create_image(
        &mut self,
        name: &str,
        pic: &[u8],
        width: i32,
        height: i32,
        mipmap: bool,
        allow_picmip: bool,
        wrap_clamp_mode: u32,
    ) -> Q3Result<ImageIndex> {
        let _ = (
            name,
            pic,
            width,
            height,
            mipmap,
            allow_picmip,
            wrap_clamp_mode,
        );
        todo!("R_CreateImage")
    }

    /// `R_FindImageFile`: finds or loads an image (`R_LoadImage` tries the
    /// name, then .jpg for .tga). `None` if it can't be found.
    pub fn r_find_image_file(
        &mut self,
        com: &mut Common,
        name: &str,
        mipmap: bool,
        allow_picmip: bool,
        wrap_clamp_mode: u32,
    ) -> Q3Result<Option<ImageIndex>> {
        let _ = (com, name, mipmap, allow_picmip, wrap_clamp_mode);
        todo!("R_FindImageFile")
    }

    /// `R_SetColorMappings`: overbright bits, gamma and intensity tables,
    /// hardware gamma (`GLimp_SetGamma` → `window.set_gamma`). Clamps
    /// `r_intensity` / `r_gamma` with `Cvar_Set`.
    pub fn r_set_color_mappings(&mut self, com: &mut Common) {
        let _ = com;
        todo!("R_SetColorMappings")
    }

    /// `R_GammaCorrect`: applies the gamma table to RGB bytes.
    pub fn r_gamma_correct(&self, buffer: &mut [u8]) {
        let _ = buffer;
        todo!("R_GammaCorrect")
    }

    /// `R_InitFogTable`.
    pub fn r_init_fog_table(&mut self) {
        todo!("R_InitFogTable")
    }

    /// `R_FogFactor`: fog density for fog texture coordinates.
    pub fn r_fog_factor(&self, s: f32, t: f32) -> f32 {
        let _ = (s, t);
        todo!("R_FogFactor")
    }

    /// `R_InitImages`: clears the image hash, sets the color mappings and
    /// creates the built-in images (`R_CreateBuiltinImages`).
    pub fn r_init_images(&mut self, com: &mut Common) -> Q3Result<()> {
        let _ = com;
        todo!("R_InitImages")
    }

    /// `R_DeleteTextures`: deletes every GL texture and forgets the images.
    pub fn r_delete_textures(&mut self) {
        todo!("R_DeleteTextures")
    }

    /// `R_InitSkins`: skin 0 is the default skin (one surface with the
    /// default shader).
    pub fn r_init_skins(&mut self) {
        todo!("R_InitSkins")
    }

    /// `RE_RegisterSkin`: loads a .skin file; returns the skin handle (0 on
    /// failure).
    pub fn re_register_skin(&mut self, com: &mut Common, name: &str) -> Q3Result<i32> {
        let _ = (com, name);
        todo!("RE_RegisterSkin")
    }

    /// `R_GetSkinByHandle`: out of range handles give the default skin.
    pub fn r_get_skin_by_handle(&self, h_skin: i32) -> &Skin {
        let _ = h_skin;
        todo!("R_GetSkinByHandle")
    }

    /// `R_SkinList_f` (`skinlist`).
    pub fn r_skin_list_f(&self) {
        todo!("R_SkinList_f")
    }
}
