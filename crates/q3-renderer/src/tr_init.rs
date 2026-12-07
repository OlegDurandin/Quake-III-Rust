//! Renderer start-up and shutdown, GL setup (`InitOpenGL`, extensions,
//! `GL_SetDefaultState`), console commands (screenshots, `gfxinfo`, ...)
//! and the client interface (`GetRefAPI` → `impl Renderer`). Port of
//! `tr_init.c`. Group C.
//!
//! `R_Init` registers the renderer's commands with owner
//! `CmdOwner::Client`; the client hands unknown commands to
//! [`Renderer::execute_command`], which dispatches in
//! [`TrRenderer::r_execute_command`]. `glConfig.vidWidth/vidHeight` come
//! from the [`ContextInfo`](crate::glimp::ContextInfo) of `set_mode`
//! (physical pixels: a retina 640x480 window is 1280x960).

use q3_client::refapi::{
    FontInfo, GlConfig, MarkFragment, Orientation, PolyVert, RefDef, RefEntity, Renderer,
    StereoFrame,
};
use q3_common::common::Common;
use q3_common::error::Q3Result;
use q3_shared::math::Vec3;

use crate::TrRenderer;

/// The commands `R_Register` adds (`imagelist`, ...).
pub const RENDERER_COMMANDS: &[&str] = &[
    "imagelist",
    "shaderlist",
    "skinlist",
    "modellist",
    "modelist",
    "screenshot",
    "screenshotJPEG",
    "gfxinfo",
];

impl TrRenderer {
    /// `R_Init`: registers cvars and commands, starts GL (`InitOpenGL`:
    /// `window.set_mode`, `Gl::load`, extensions, `GL_SetDefaultState`),
    /// builds the function tables and initializes images, shaders, skins,
    /// models and fonts.
    pub fn r_init(&mut self, com: &mut Common) -> Q3Result<()> {
        let _ = com;
        todo!("R_Init")
    }

    /// `RE_Shutdown`: removes the commands, deletes the textures, and with
    /// `destroy_window` shuts the GL context down (`GLimp_Shutdown`).
    /// Clears `tr`.
    pub fn re_shutdown(&mut self, com: &mut Common, destroy_window: bool) {
        let _ = (com, destroy_window);
        todo!("RE_Shutdown")
    }

    /// `RE_EndRegistration`: touches all images (`RB_ShowImages`) so they
    /// are resident.
    pub fn re_end_registration(&mut self, com: &mut Common) -> Q3Result<()> {
        let _ = com;
        todo!("RE_EndRegistration")
    }

    /// `GL_CheckErrors`: ERR_FATAL on a GL error unless
    /// `r_ignoreGLErrors`.
    pub fn gl_check_errors(&mut self) -> Q3Result<()> {
        todo!("GL_CheckErrors")
    }

    /// `GL_SetDefaultState`.
    pub fn gl_set_default_state(&mut self) {
        todo!("GL_SetDefaultState")
    }

    /// `R_GetModeInfo`: `(width, height, window_aspect)` of video mode
    /// `mode` (-1 = `r_customwidth`/`r_customheight`); `None` if invalid.
    pub fn r_get_mode_info(&self, mode: i32) -> Option<(i32, i32, f32)> {
        let _ = mode;
        todo!("R_GetModeInfo")
    }

    /// `RB_TakeScreenshotCmd` (the back end half of `screenshot`): reads
    /// the framebuffer and writes a .tga (or .jpg) with `com.fs`.
    #[allow(clippy::too_many_arguments)]
    pub fn rb_take_screenshot_cmd(
        &mut self,
        com: &mut Common,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        file_name: &str,
        jpeg: bool,
    ) -> Q3Result<()> {
        let _ = (com, x, y, width, height, file_name, jpeg);
        todo!("RB_TakeScreenshotCmd")
    }

    /// Runs renderer console command `name` (arguments in `com.args`):
    /// `R_ImageList_f`, `R_ShaderList_f`, `R_SkinList_f`, `R_Modellist_f`,
    /// `R_ModeList_f`, `R_ScreenShot_f`, `R_ScreenShotJPEG_f`, `GfxInfo_f`.
    /// False if it isn't one of [`RENDERER_COMMANDS`].
    pub fn r_execute_command(&mut self, com: &mut Common, name: &str) -> Q3Result<bool> {
        let _ = (com, name);
        todo!("renderer commands")
    }
}

/// `GetRefAPI`: the client's view of the renderer.
impl Renderer for TrRenderer {
    fn shutdown(&mut self, com: &mut Common, destroy_window: bool) {
        self.re_shutdown(com, destroy_window)
    }
    fn begin_registration(&mut self, com: &mut Common) -> Q3Result<GlConfig> {
        self.re_begin_registration(com)
    }
    fn register_model(&mut self, com: &mut Common, name: &str) -> Q3Result<i32> {
        self.re_register_model(com, name)
    }
    fn register_skin(&mut self, com: &mut Common, name: &str) -> Q3Result<i32> {
        self.re_register_skin(com, name)
    }
    fn register_shader(&mut self, com: &mut Common, name: &str) -> Q3Result<i32> {
        self.re_register_shader(com, name)
    }
    fn register_shader_no_mip(&mut self, com: &mut Common, name: &str) -> Q3Result<i32> {
        self.re_register_shader_no_mip(com, name)
    }
    fn load_world(&mut self, com: &mut Common, name: &str) -> Q3Result<()> {
        self.re_load_world_map(com, name)
    }
    fn set_world_vis_data(&mut self, vis: &[u8]) {
        self.re_set_world_vis_data(vis)
    }
    fn end_registration(&mut self, com: &mut Common) -> Q3Result<()> {
        self.re_end_registration(com)
    }
    fn clear_scene(&mut self) {
        self.re_clear_scene()
    }
    fn add_ref_entity_to_scene(&mut self, re: &RefEntity) -> Q3Result<()> {
        self.re_add_ref_entity_to_scene(re)
    }
    fn add_poly_to_scene(&mut self, shader: i32, verts: &[PolyVert], num: i32) -> Q3Result<()> {
        self.re_add_poly_to_scene(shader, verts, num)
    }
    fn light_for_point(&mut self, point: Vec3) -> Option<(Vec3, Vec3, Vec3)> {
        self.r_light_for_point(point)
    }
    fn add_light_to_scene(&mut self, org: Vec3, intensity: f32, r: f32, g: f32, b: f32) {
        self.re_add_light_to_scene(org, intensity, r, g, b)
    }
    fn add_additive_light_to_scene(&mut self, org: Vec3, intensity: f32, r: f32, g: f32, b: f32) {
        self.re_add_additive_light_to_scene(org, intensity, r, g, b)
    }
    fn render_scene(&mut self, com: &mut Common, fd: &RefDef) -> Q3Result<()> {
        self.re_render_scene(com, fd)
    }
    fn set_color(&mut self, rgba: Option<[f32; 4]>) {
        self.re_set_color(rgba)
    }
    fn draw_stretch_pic(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        s1: f32,
        t1: f32,
        s2: f32,
        t2: f32,
        shader: i32,
    ) {
        self.re_stretch_pic(x, y, w, h, s1, t1, s2, t2, shader)
    }
    fn draw_stretch_raw(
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
        self.re_stretch_raw(com, x, y, w, h, cols, rows, data, client, dirty)
    }
    fn upload_cinematic(
        &mut self,
        w: i32,
        h: i32,
        cols: i32,
        rows: i32,
        data: &[u8],
        client: i32,
        dirty: bool,
    ) {
        self.re_upload_cinematic(w, h, cols, rows, data, client, dirty)
    }
    fn begin_frame(&mut self, com: &mut Common, stereo: StereoFrame) -> Q3Result<()> {
        self.re_begin_frame(com, stereo)
    }
    fn end_frame(&mut self, com: &mut Common) -> Q3Result<(i32, i32)> {
        self.re_end_frame(com)
    }
    fn mark_fragments(
        &mut self,
        points: &[Vec3],
        projection: Vec3,
        point_buffer: &mut [Vec3],
        fragment_buffer: &mut [MarkFragment],
    ) -> i32 {
        self.r_mark_fragments(points, projection, point_buffer, fragment_buffer)
    }
    fn lerp_tag(
        &mut self,
        model: i32,
        start_frame: i32,
        end_frame: i32,
        frac: f32,
        tag_name: &str,
    ) -> Option<Orientation> {
        self.r_lerp_tag(model, start_frame, end_frame, frac, tag_name)
    }
    fn model_bounds(&mut self, model: i32) -> (Vec3, Vec3) {
        self.r_model_bounds(model)
    }
    fn register_font(
        &mut self,
        com: &mut Common,
        font_name: &str,
        point_size: i32,
    ) -> Q3Result<FontInfo> {
        self.re_register_font(com, font_name, point_size)
    }
    fn remap_shader(
        &mut self,
        com: &mut Common,
        old_shader: &str,
        new_shader: &str,
        offset_time: &str,
    ) -> Q3Result<()> {
        self.r_remap_shader(com, old_shader, new_shader, offset_time)
    }
    fn get_entity_token(&mut self) -> Option<String> {
        self.r_get_entity_token()
    }
    fn in_pvs(&mut self, p1: Vec3, p2: Vec3) -> bool {
        self.r_in_pvs(p1, p2)
    }
    fn execute_command(&mut self, com: &mut Common, name: &str) -> Q3Result<bool> {
        self.r_execute_command(com, name)
    }
}
