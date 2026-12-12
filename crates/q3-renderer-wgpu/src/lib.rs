//! The renderer on wgpu (our extension; `cl_renderer wgpu`).
//!
//! The front end is `q3-renderer`'s [`TrRenderer`], run without GL: it
//! loads the world, shaders, images and models, culls and sorts, and
//! tessellates batches into `tr.tess` exactly as for OpenGL. This crate
//! replaces the GPU side through the seams of
//! [`q3_renderer::backend`]:
//!
//! - [`device`]: instance, surface, adapter and device; present
//!   (`GLimp_Init`, `GLimp_EndFrame`).
//! - [`textures`]: the images uploaded by `R_CreateImage` (`Upload32`) and
//!   the cinematics.
//! - [`pipelines`]: render pipelines for the shader stages and their WGSL
//!   in `shaders/`.
//! - [`backend`]: [`WgpuBackend`], running the render commands
//!   (`RB_ExecuteRenderCommands`).
//! - [`stage`]: [`WgpuTessSink`], drawing a finished batch (the stage
//!   iterators of `RB_EndSurface`).
//! - [`frame`]: the recording of a frame the two share.
//! - [`targets`]: the offscreen scene targets.
//! - [`post`]: post-processing and the present pass.
//!
//! Not drawn yet: the sky (`RB_StageIteratorSky`), flares
//! (`RB_RenderFlares`), stencil shadows (`r_shadows 2`), `r_showImages`,
//! `r_shownormals`; see the TODOs in [`stage`] and [`backend`].

pub mod backend;
pub mod device;
pub mod frame;
pub mod pipelines;
pub mod post;
pub mod stage;
pub mod targets;
pub mod textures;

pub use backend::WgpuBackend;
pub use stage::WgpuTessSink;

use std::cell::RefCell;
use std::rc::Rc;

use q3_renderer::TrRenderer;
use q3_renderer::glimp::SurfaceWindow;

/// The wgpu renderer drawing into `window`, not yet started (the client's
/// `BeginRegistration` runs `R_Init`, which opens the window and makes the
/// device).
pub fn create(window: Box<dyn SurfaceWindow>) -> TrRenderer {
    let frame = Rc::new(RefCell::new(frame::Frame::new(backend::initial_targets())));
    TrRenderer::with_backend(Box::new(WgpuBackend::new(window, frame.clone())), Box::new(WgpuTessSink::new(frame)))
}
