//! The back end: GL state caching, executing the render command list,
//! drawing sorted surfaces and 2D pics, raw (cinematic) images. Port of
//! `tr_backend.c`. Group D. `RB_RenderThread` is gone (no SMP).

use q3_common::common::Common;
use q3_common::error::Q3Result;

use crate::{CullType, ImageIndex, TrRenderer};

impl TrRenderer {
    /// `GL_Bind`: binds `image` on the current TMU (`r_nobind` binds the
    /// default image).
    pub fn gl_bind(&mut self, image: ImageIndex) {
        let _ = image;
        todo!("GL_Bind")
    }

    /// `GL_SelectTexture`: unit 0 or 1; ERR_DROP otherwise.
    pub fn gl_select_texture(&mut self, unit: i32) -> Q3Result<()> {
        let _ = unit;
        todo!("GL_SelectTexture")
    }

    /// `GL_Cull`.
    pub fn gl_cull(&mut self, cull_type: CullType) {
        let _ = cull_type;
        todo!("GL_Cull")
    }

    /// `GL_TexEnv`: `GL_MODULATE`, `GL_REPLACE`, `GL_DECAL` or `GL_ADD`;
    /// ERR_DROP otherwise.
    pub fn gl_tex_env(&mut self, env: u32) -> Q3Result<()> {
        let _ = env;
        todo!("GL_TexEnv")
    }

    /// `GL_State`: applies the changed `GLS_*` bits; ERR_DROP for invalid
    /// blend bits.
    pub fn gl_state(&mut self, state_bits: u32) -> Q3Result<()> {
        let _ = state_bits;
        todo!("GL_State")
    }

    /// `RB_ExecuteRenderCommands`: runs `back_end_data.commands` (the
    /// screenshot command writes with `com.fs`).
    pub fn rb_execute_render_commands(&mut self, com: &mut Common) -> Q3Result<()> {
        let _ = com;
        todo!("RB_ExecuteRenderCommands")
    }

    /// `RB_ShowImages`: draws every image (`r_showImages`) and finishes.
    pub fn rb_show_images(&mut self) -> Q3Result<()> {
        todo!("RB_ShowImages")
    }

    /// `RE_StretchRaw`: draws a raw RGBA frame (cinematics) into a screen
    /// rectangle through scratch image `client`. ERR_DROP if `cols`/`rows`
    /// aren't powers of two.
    #[allow(clippy::too_many_arguments)]
    pub fn re_stretch_raw(
        &mut self,
        com: &mut Common,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        cols: i32,
        rows: i32,
        data: &[u8],
        client: i32,
        dirty: bool,
    ) -> Q3Result<()> {
        let _ = (com, x, y, w, h, cols, rows, data, client, dirty);
        todo!("RE_StretchRaw")
    }

    /// `RE_UploadCinematic`: uploads a raw frame into scratch image
    /// `client` (for `videoMap` shaders).
    #[allow(clippy::too_many_arguments)]
    pub fn re_upload_cinematic(
        &mut self,
        w: i32,
        h: i32,
        cols: i32,
        rows: i32,
        data: &[u8],
        client: i32,
        dirty: bool,
    ) {
        let _ = (w, h, cols, rows, data, client, dirty);
        todo!("RE_UploadCinematic")
    }
}
