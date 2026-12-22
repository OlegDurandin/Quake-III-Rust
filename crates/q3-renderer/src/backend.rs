//! Seams for a GPU back end other than OpenGL (our extension).
//!
//! The renderer's front end (`tr_main`, `tr_world`, `tr_scene`, `tr_bsp`,
//! `tr_shader`, models, the tessellator in `tr_surface` and the
//! `tr_shade_calc` vertex math) runs on the CPU and never needs GL. A
//! [`Backend`] replaces what does: `GLimp_Init`/`InitOpenGL`, the texture
//! uploads of `R_CreateImage` and the cinematics, `RB_ExecuteRenderCommands`
//! and `GLimp_Shutdown`. A [`TessSink`] replaces the stage iterators that
//! `RB_EndSurface` hands a finished batch to.
//!
//! A renderer made with [`TrRenderer::with_backend`] has no GL context
//! (`gl` stays `None`) and a null [`GlWindow`](crate::GlWindow); each hook
//! takes its backend or sink out of the renderer (`Option::take`), calls
//! it with `&mut TrRenderer`, and puts it back. Without a backend every
//! path is the GL one, unchanged.

use q3_common::common::Common;
use q3_common::error::Q3Result;

use crate::glimp::{ContextInfo, GlWindow, PresentParams, VideoMode};
use crate::tr_image::UploadPlan;
use crate::{Image, ImageIndex, RenderCommand, TrRenderer};

/// A GPU back end in place of OpenGL.
pub trait Backend {
    /// `GLimp_Init` / `InitOpenGL`: opens the window for the mode the
    /// `r_mode`/`r_fullscreen` cvars ask for (as `glimp_init`, see
    /// [`TrRenderer::glimp_mode_attempts`]), creates the device and fills
    /// `tr.gl_config` ([`TrRenderer::glimp_fill_config`], then the strings,
    /// `max_texture_size`, two texture units and `device_supports_gamma`).
    /// Called by `R_Init` while `glConfig.vidWidth` is 0.
    fn init(&mut self, tr: &mut TrRenderer, com: &mut Common) -> Q3Result<()>;
    /// `Upload32` for a new image `index`: `plan` is what GL would get
    /// (picmip, light scale and the mip chain already applied by
    /// [`prepare_upload32`](crate::tr_image::prepare_upload32)); `image`
    /// holds the name, wrap mode, mipmap flag and upload size.
    fn upload_image(&mut self, index: ImageIndex, image: &Image, plan: &UploadPlan);
    /// Our extension (stage 4): whether the back end draws material maps,
    /// so the front end looks for them next to each mipmapped image
    /// ([`crate::tr_image::material_map_names`]) and hands them over in
    /// [`UploadPlan::material`]. No by default.
    fn wants_material_maps(&self) -> bool {
        false
    }
    /// Our extension: how much the occlusion of a material map (`_orm`'s
    /// red) darkens the colour of its image when it is loaded, 0 to 1
    /// ([`crate::tr_image::apply_occlusion`]). Read for each image. 0
    /// (none) by default.
    fn material_occlusion(&self) -> f32 {
        0.0
    }
    /// Our extension: how many times larger the map loader makes the
    /// lightmap pages, smoothing them with a cubic B-spline
    /// ([`crate::lightmap_upsample`]). Read at each map load. 1 (retail)
    /// by default.
    fn lightmap_scale(&self) -> usize {
        1
    }
    /// Our extension: whether the map loader bakes bounced light into the
    /// lightmaps, vertex colours and light grid, and how
    /// ([`crate::light_bounce`]). Read at each map load. Not by default.
    fn light_bounce(&self) -> Option<crate::light_bounce::BounceParams> {
        None
    }
    /// Our extension: the side in pixels of the cube map faces of the
    /// reflection probes the back end wants rendered ([`crate::probes`]),
    /// 0 for none (the default). Read at the first world view of a map.
    fn probe_face_size(&self) -> u32 {
        0
    }
    /// `RE_UploadCinematic` / `RE_StretchRaw`: replaces the pixels of
    /// image `index` (a scratch image) with `width * height` RGBA, unmipped
    /// and clamped; the size may change.
    fn update_image(&mut self, index: ImageIndex, width: i32, height: i32, rgba: &[u8]);
    /// `RB_ExecuteRenderCommands`: runs a frame's commands. `tr` is the
    /// renderer, with the draw surfaces, entities and polys of the frame
    /// in `tr.back_end_data`; the list itself is taken out of it for the
    /// call.
    fn execute(&mut self, tr: &mut TrRenderer, com: &mut Common, cmds: &[RenderCommand]) -> Q3Result<()>;
    /// `R_SetColorMappings`: how the frame is to be presented (gamma,
    /// overbright bits, tonemapping).
    fn set_present(&mut self, params: PresentParams);
    /// `RE_StretchRaw`'s quad: draws scratch image `image` (just updated
    /// through [`Backend::update_image`], `cols` x `rows` pixels) into the
    /// virtual-screen rectangle `x, y, w, h` as GL does right away
    /// (`RB_SetGL2D`, colour `tr.identityLight`, half-texel insets). The
    /// queue is already flushed (`R_SyncRenderThread`), so the draw lands
    /// after everything queued before it.
    #[allow(clippy::too_many_arguments)]
    fn stretch_raw(&mut self, _tr: &mut TrRenderer, _x: i32, _y: i32, _w: i32, _h: i32, _cols: i32, _rows: i32, _image: ImageIndex) {}
    /// `qglReadPixels` of the whole last finished frame for `levelshot`
    /// (`R_LevelShot`): `vid_width * vid_height` RGB, bottom row first,
    /// already through the present pass (gamma and overbright applied).
    /// `None` if the back end can't read it back.
    fn read_pixels(&mut self, _tr: &mut TrRenderer) -> Option<Vec<u8>> {
        None
    }
    /// `RE_Shutdown`: drops the images; with `destroy_window` also the
    /// device, the surface and the window (`GLimp_Shutdown`), after which
    /// [`Backend::init`] runs again.
    fn shutdown(&mut self, destroy_window: bool);
}

/// Draws a finished tessellator batch: what `RB_EndSurface` hands to the
/// shader's stage iterator (`tess.currentStageIteratorFunc`). Called with
/// `tr.tess` full (also re-entrantly from `tr_surface` when a batch
/// overflows); the sink must leave `tess.num_indexes` alone, which
/// `RB_EndSurface` clears.
pub trait TessSink {
    fn flush(&mut self, tr: &mut TrRenderer) -> Q3Result<()>;
}

/// The [`GlWindow`] of a renderer with a [`Backend`]: it has no GL
/// context, and every call is a no-op (the backend owns the real window).
pub(crate) struct NullGlWindow;

impl GlWindow for NullGlWindow {
    fn set_mode(&mut self, _mode: VideoMode) -> Option<ContextInfo> {
        None
    }
    fn drawable_size(&self) -> (i32, i32) {
        (0, 0)
    }
    fn get_proc_address(&self, _name: &str) -> *const std::ffi::c_void {
        std::ptr::null()
    }
    fn swap_buffers(&mut self) {}
    fn shutdown(&mut self, _destroy_window: bool) {}
}

impl TrRenderer {
    /// A renderer that draws through `backend` and `sink` instead of
    /// OpenGL (our extension). Not yet started, like [`TrRenderer::new`].
    pub fn with_backend(backend: Box<dyn Backend>, sink: Box<dyn TessSink>) -> TrRenderer {
        let mut r = TrRenderer::new(Box::new(NullGlWindow));
        r.backend = Some(backend);
        r.tess_sink = Some(sink);
        r.has_backend = true;
        r
    }

    /// Runs `f` with the backend taken out of the renderer (so it can get
    /// `&mut self`), then puts it back. `None` without a backend.
    pub fn with_backend_mut<R>(&mut self, f: impl FnOnce(&mut dyn Backend, &mut TrRenderer) -> R) -> Option<R> {
        let mut backend = self.backend.take()?;
        let r = f(backend.as_mut(), self);
        self.backend = Some(backend);
        Some(r)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use q3_client::refapi::StereoFrame;

    use super::*;
    use crate::tr_model::test_util::retail_common;

    /// What the renderer asked of [`Mock`].
    #[derive(Default)]
    struct Log {
        inits: usize,
        uploads: Vec<(ImageIndex, String, usize)>,
        commands: Vec<RenderCommand>,
        presents: usize,
        shutdowns: Vec<bool>,
        flushes: usize,
    }

    struct Mock(Rc<RefCell<Log>>);

    impl Backend for Mock {
        fn init(&mut self, tr: &mut TrRenderer, com: &mut Common) -> Q3Result<()> {
            self.0.borrow_mut().inits += 1;
            let (m, fullscreen) = tr.glimp_mode_attempts()[0];
            let (vm, aspect) = tr.glimp_video_mode(com, m, fullscreen).expect("a valid mode");
            let ctx = ContextInfo { width: vm.width, height: vm.height, color_bits: 32, depth_bits: 24, stencil_bits: 8, ..Default::default() };
            tr.glimp_fill_config(com, m, &ctx, aspect);
            tr.gl_config.max_texture_size = 4096;
            tr.gl_config.max_active_textures = 2;
            tr.gl_config.device_supports_gamma = 1;
            Ok(())
        }
        fn upload_image(&mut self, index: ImageIndex, image: &Image, plan: &UploadPlan) {
            self.0.borrow_mut().uploads.push((index, image.name.clone(), plan.levels.len()));
        }
        fn update_image(&mut self, _index: ImageIndex, _width: i32, _height: i32, _rgba: &[u8]) {}
        fn execute(&mut self, _tr: &mut TrRenderer, _com: &mut Common, cmds: &[RenderCommand]) -> Q3Result<()> {
            self.0.borrow_mut().commands.extend_from_slice(cmds);
            Ok(())
        }
        fn set_present(&mut self, _params: PresentParams) {
            self.0.borrow_mut().presents += 1;
        }
        fn shutdown(&mut self, destroy_window: bool) {
            self.0.borrow_mut().shutdowns.push(destroy_window);
        }
    }

    struct Sink(Rc<RefCell<Log>>);

    impl TessSink for Sink {
        fn flush(&mut self, _tr: &mut TrRenderer) -> Q3Result<()> {
            self.0.borrow_mut().flushes += 1;
            Ok(())
        }
    }

    /// The headless renderer starts, uploads every image through the
    /// backend, hands it the frame's commands and the batches, and shuts
    /// it down; no GL is touched.
    #[test]
    fn headless_renderer_drives_the_backend() {
        let Some(mut com) = retail_common() else { return };
        let log = Rc::new(RefCell::new(Log::default()));
        let mut r = TrRenderer::with_backend(Box::new(Mock(log.clone())), Box::new(Sink(log.clone())));

        let config = r.re_begin_registration(&mut com).expect("R_Init");
        assert_eq!((config.vid_width, config.vid_height), (640, 480));
        assert!(r.gl.is_none());
        let n = r.re_register_shader(&mut com, "textures/base_wall/metalfloor_wall_15ow").unwrap();
        assert!(n > 0);
        {
            let log = log.borrow();
            assert_eq!(log.inits, 1);
            assert!(log.presents >= 1);
            // every image, in order, with its mips
            let indices: Vec<_> = log.uploads.iter().map(|u| u.0).collect();
            assert_eq!(indices, (0..r.tr.images.len()).collect::<Vec<_>>());
            assert!(log.uploads.iter().all(|u| u.2 >= 1));
            assert_eq!(log.uploads[r.tr.white_image].1, "*white");
        }

        r.re_begin_frame(&mut com, StereoFrame::Center).unwrap();
        r.re_stretch_pic(0.0, 0.0, 64.0, 64.0, 0.0, 0.0, 1.0, 1.0, n);
        r.re_end_frame(&mut com).unwrap();
        assert_eq!(log.borrow().commands.last(), Some(&RenderCommand::SwapBuffers));
        assert!(r.back_end_data.commands.cmds.is_empty());

        // a batch goes to the sink, which leaves the count to RB_EndSurface
        r.rb_begin_surface(r.tr.default_shader, 0);
        r.tess.num_indexes = 3;
        r.tess.num_vertexes = 3;
        r.rb_end_surface().unwrap();
        assert_eq!(log.borrow().flushes, 1);
        assert_eq!(r.tess.num_indexes, 0);

        r.re_shutdown(&mut com, false);
        r.re_begin_registration(&mut com).unwrap();
        // the device survives a shutdown that keeps the window
        assert_eq!(log.borrow().inits, 1);
        r.re_shutdown(&mut com, true);
        assert_eq!(log.borrow().shutdowns, vec![false, true]);
        assert!(r.backend.is_some() && r.tess_sink.is_some());
    }
}
