//! The new renderer, `cl_renderer next` (our extension).
//!
//! It is a [`Backend`] and [`TessSink`] for the `q3-renderer` front end,
//! like `q3-renderer-wgpu`, and is grown by replacement (DECISIONS.md, D2):
//! it starts by handing every call to the current wgpu back end, so its
//! picture is the same, and takes the frame over one step at a time
//! (stage 3: tonemapping, PBR, lights and shadows, TAA, fog, SSAO and
//! reflections, GI). The `gl` and `wgpu` renderers stay unchanged for
//! comparison.
//!
//! Stage 2 state: no step taken yet; [`NextBackend`] forwards everything.

use std::cell::RefCell;
use std::rc::Rc;

use q3_common::common::Common;
use q3_common::error::Q3Result;
use q3_renderer::backend::{Backend, TessSink};
use q3_renderer::glimp::{PresentParams, SurfaceWindow};
use q3_renderer::tr_image::UploadPlan;
use q3_renderer::{Image, ImageIndex, RenderCommand, TrRenderer};
use q3_renderer_wgpu::frame::Frame;
use q3_renderer_wgpu::{WgpuBackend, WgpuTessSink};

/// The new renderer drawing into `window`, not yet started (the client's
/// `BeginRegistration` runs `R_Init`, which opens the window and makes the
/// device), as [`q3_renderer_wgpu::create`].
pub fn create(window: Box<dyn SurfaceWindow>) -> TrRenderer {
    let frame = Rc::new(RefCell::new(Frame::new(q3_renderer_wgpu::backend::initial_targets())));
    let base = WgpuBackend::new(window, frame.clone());
    TrRenderer::with_backend(Box::new(NextBackend { base }), Box::new(NextTessSink { base: WgpuTessSink::new(frame) }))
}

/// The back end of `cl_renderer next`: the wgpu back end it is taking
/// over from, plus (from stage 3) the steps it draws itself.
pub struct NextBackend {
    /// The current wgpu back end, which still draws what no step has taken.
    base: WgpuBackend,
}

impl Backend for NextBackend {
    fn init(&mut self, tr: &mut TrRenderer, com: &mut Common) -> Q3Result<()> {
        self.base.init(tr, com)?;
        q3_shared::com_printf!("...renderer: next (stage 2: drawn by the wgpu back end)\n");
        Ok(())
    }
    fn upload_image(&mut self, index: ImageIndex, image: &Image, plan: &UploadPlan) {
        self.base.upload_image(index, image, plan);
    }
    fn update_image(&mut self, index: ImageIndex, width: i32, height: i32, rgba: &[u8]) {
        self.base.update_image(index, width, height, rgba);
    }
    fn execute(&mut self, tr: &mut TrRenderer, com: &mut Common, cmds: &[RenderCommand]) -> Q3Result<()> {
        self.base.execute(tr, com, cmds)
    }
    fn set_present(&mut self, params: PresentParams) {
        self.base.set_present(params);
    }
    fn stretch_raw(&mut self, tr: &mut TrRenderer, x: i32, y: i32, w: i32, h: i32, cols: i32, rows: i32, image: ImageIndex) {
        self.base.stretch_raw(tr, x, y, w, h, cols, rows, image);
    }
    fn read_pixels(&mut self, tr: &mut TrRenderer) -> Option<Vec<u8>> {
        self.base.read_pixels(tr)
    }
    fn shutdown(&mut self, destroy_window: bool) {
        self.base.shutdown(destroy_window);
    }
}

/// The batches of the front end's tessellator, recorded into the frame
/// the back end draws.
pub struct NextTessSink {
    base: WgpuTessSink,
}

impl TessSink for NextTessSink {
    fn flush(&mut self, tr: &mut TrRenderer) -> Q3Result<()> {
        self.base.flush(tr)
    }
}
