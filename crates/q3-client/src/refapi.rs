//! The renderer interface.
//!
//! Port of `tr_public.h` (`refexport_t`). The `tr_types.h` structs live in
//! [`q3_shared::tr_types`] (the cgame and ui modules use them too) and are
//! re-exported here. [`NullRenderer`] draws nothing (dedicated use, tests).

use q3_common::common::Common;
use q3_common::error::Q3Result;
use q3_shared::math::Vec3;

pub use q3_shared::tr_types::*;

/// `refexport_t`: what the client needs from the renderer. Handles are
/// `qhandle_t` (0 = none / default).
///
/// The C renderer reaches the engine through `refimport_t ri`; here the
/// entry points that load files, register commands, set cvars or flush the
/// back end (which may write screenshots) get the engine core as `com`.
/// Entry points that can `Com_Error` in C return a [`Q3Result`].
pub trait Renderer {
    /// `Shutdown`.
    fn shutdown(&mut self, com: &mut Common, destroy_window: bool);
    /// `BeginRegistration`: starts the renderer (if needed) and returns its
    /// configuration.
    fn begin_registration(&mut self, com: &mut Common) -> Q3Result<GlConfig>;
    fn register_model(&mut self, com: &mut Common, name: &str) -> Q3Result<i32>;
    fn register_skin(&mut self, com: &mut Common, name: &str) -> Q3Result<i32>;
    fn register_shader(&mut self, com: &mut Common, name: &str) -> Q3Result<i32>;
    fn register_shader_no_mip(&mut self, com: &mut Common, name: &str) -> Q3Result<i32>;
    fn load_world(&mut self, com: &mut Common, name: &str) -> Q3Result<()>;
    /// `SetWorldVisData`: the collision model's PVS, shared with the
    /// renderer.
    fn set_world_vis_data(&mut self, vis: &[u8]);
    fn end_registration(&mut self, com: &mut Common) -> Q3Result<()>;
    fn clear_scene(&mut self);
    fn add_ref_entity_to_scene(&mut self, re: &RefEntity) -> Q3Result<()>;
    /// `AddPolyToScene`: `num` polys of `verts.len() / num` vertexes each.
    fn add_poly_to_scene(&mut self, shader: i32, verts: &[PolyVert], num: i32) -> Q3Result<()>;
    /// `LightForPoint`: `(ambient, directed, dir)` or `None` if there is no
    /// light grid.
    fn light_for_point(&mut self, point: Vec3) -> Option<(Vec3, Vec3, Vec3)>;
    fn add_light_to_scene(&mut self, org: Vec3, intensity: f32, r: f32, g: f32, b: f32);
    fn add_additive_light_to_scene(&mut self, org: Vec3, intensity: f32, r: f32, g: f32, b: f32);
    fn render_scene(&mut self, com: &mut Common, fd: &RefDef) -> Q3Result<()>;
    /// `SetColor`; `None` = 1,1,1,1.
    fn set_color(&mut self, rgba: Option<[f32; 4]>);
    #[allow(clippy::too_many_arguments)]
    fn draw_stretch_pic(&mut self, x: f32, y: f32, w: f32, h: f32, s1: f32, t1: f32, s2: f32, t2: f32, shader: i32);
    #[allow(clippy::too_many_arguments)]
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
    ) -> Q3Result<()>;
    #[allow(clippy::too_many_arguments)]
    fn upload_cinematic(&mut self, w: i32, h: i32, cols: i32, rows: i32, data: &[u8], client: i32, dirty: bool);
    fn begin_frame(&mut self, com: &mut Common, stereo: StereoFrame) -> Q3Result<()>;
    /// `EndFrame`: `(frontEndMsec, backEndMsec)`.
    fn end_frame(&mut self, com: &mut Common) -> Q3Result<(i32, i32)>;
    /// `MarkFragments`: fills `points` and `fragments` (up to their
    /// lengths) and returns the number of fragments.
    fn mark_fragments(
        &mut self,
        points: &[Vec3],
        projection: Vec3,
        point_buffer: &mut [Vec3],
        fragment_buffer: &mut [MarkFragment],
    ) -> i32;
    /// `LerpTag`: `None` if the tag isn't found (C returns qfalse and an
    /// identity tag).
    fn lerp_tag(&mut self, model: i32, start_frame: i32, end_frame: i32, frac: f32, tag_name: &str) -> Option<Orientation>;
    /// `ModelBounds`: `(mins, maxs)`.
    fn model_bounds(&mut self, model: i32) -> (Vec3, Vec3);
    fn register_font(&mut self, com: &mut Common, font_name: &str, point_size: i32) -> Q3Result<FontInfo>;
    fn remap_shader(&mut self, com: &mut Common, old_shader: &str, new_shader: &str, offset_time: &str) -> Q3Result<()>;
    /// `GetEntityToken`: the next token of the world's entity string.
    fn get_entity_token(&mut self) -> Option<String>;
    fn in_pvs(&mut self, p1: Vec3, p2: Vec3) -> bool;
    /// The renderer's console commands (`imagelist`, `screenshot`, ...,
    /// which `R_Init` adds with owner `CmdOwner::Client`): the client hands
    /// the commands it doesn't know to the renderer. The arguments are in
    /// `com.args`. False if `name` isn't a renderer command.
    fn execute_command(&mut self, _com: &mut Common, _name: &str) -> Q3Result<bool> {
        Ok(false)
    }
}

/// A renderer that draws nothing: registration hands out handles, queries
/// return empty results.
#[derive(Debug, Default)]
pub struct NullRenderer {
    next_handle: i32,
}

impl NullRenderer {
    fn handle(&mut self) -> i32 {
        self.next_handle += 1;
        self.next_handle
    }
}

impl Renderer for NullRenderer {
    fn shutdown(&mut self, _com: &mut Common, _destroy_window: bool) {
        self.next_handle = 0;
    }
    fn begin_registration(&mut self, _com: &mut Common) -> Q3Result<GlConfig> {
        let mut c = GlConfig { vid_width: 640, vid_height: 480, window_aspect: 640.0 / 480.0, ..Default::default() };
        c.renderer_string[..4].copy_from_slice(b"null");
        Ok(c)
    }
    fn register_model(&mut self, _com: &mut Common, _name: &str) -> Q3Result<i32> {
        Ok(self.handle())
    }
    fn register_skin(&mut self, _com: &mut Common, _name: &str) -> Q3Result<i32> {
        Ok(self.handle())
    }
    fn register_shader(&mut self, _com: &mut Common, _name: &str) -> Q3Result<i32> {
        Ok(self.handle())
    }
    fn register_shader_no_mip(&mut self, _com: &mut Common, _name: &str) -> Q3Result<i32> {
        Ok(self.handle())
    }
    fn load_world(&mut self, _com: &mut Common, _name: &str) -> Q3Result<()> {
        Ok(())
    }
    fn set_world_vis_data(&mut self, _vis: &[u8]) {}
    fn end_registration(&mut self, _com: &mut Common) -> Q3Result<()> {
        Ok(())
    }
    fn clear_scene(&mut self) {}
    fn add_ref_entity_to_scene(&mut self, _re: &RefEntity) -> Q3Result<()> {
        Ok(())
    }
    fn add_poly_to_scene(&mut self, _shader: i32, _verts: &[PolyVert], _num: i32) -> Q3Result<()> {
        Ok(())
    }
    fn light_for_point(&mut self, _point: Vec3) -> Option<(Vec3, Vec3, Vec3)> {
        None
    }
    fn add_light_to_scene(&mut self, _org: Vec3, _intensity: f32, _r: f32, _g: f32, _b: f32) {}
    fn add_additive_light_to_scene(&mut self, _org: Vec3, _intensity: f32, _r: f32, _g: f32, _b: f32) {}
    fn render_scene(&mut self, _com: &mut Common, _fd: &RefDef) -> Q3Result<()> {
        Ok(())
    }
    fn set_color(&mut self, _rgba: Option<[f32; 4]>) {}
    fn draw_stretch_pic(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32, _: i32) {}
    fn draw_stretch_raw(&mut self, _: &mut Common, _: i32, _: i32, _: i32, _: i32, _: i32, _: i32, _: &[u8], _: i32, _: bool) -> Q3Result<()> {
        Ok(())
    }
    fn upload_cinematic(&mut self, _: i32, _: i32, _: i32, _: i32, _: &[u8], _: i32, _: bool) {}
    fn begin_frame(&mut self, _com: &mut Common, _stereo: StereoFrame) -> Q3Result<()> {
        Ok(())
    }
    fn end_frame(&mut self, _com: &mut Common) -> Q3Result<(i32, i32)> {
        Ok((0, 0))
    }
    fn mark_fragments(&mut self, _: &[Vec3], _: Vec3, _: &mut [Vec3], _: &mut [MarkFragment]) -> i32 {
        0
    }
    fn lerp_tag(&mut self, _: i32, _: i32, _: i32, _: f32, _: &str) -> Option<Orientation> {
        None
    }
    fn model_bounds(&mut self, _model: i32) -> (Vec3, Vec3) {
        (Vec3::ZERO, Vec3::ZERO)
    }
    fn register_font(&mut self, _com: &mut Common, _font_name: &str, _point_size: i32) -> Q3Result<FontInfo> {
        Ok(FontInfo::default())
    }
    fn remap_shader(&mut self, _: &mut Common, _: &str, _: &str, _: &str) -> Q3Result<()> {
        Ok(())
    }
    fn get_entity_token(&mut self) -> Option<String> {
        None
    }
    fn in_pvs(&mut self, _p1: Vec3, _p2: Vec3) -> bool {
        true
    }
}
