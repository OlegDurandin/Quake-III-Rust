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
//!
//! Milestone M0: the window opens, every image is uploaded, and each
//! frame is cleared to dark blue and presented; the drawing commands are
//! still to do.

pub mod backend;
pub mod device;
pub mod pipelines;
pub mod stage;
pub mod textures;

pub use backend::WgpuBackend;
pub use stage::WgpuTessSink;

use q3_renderer::TrRenderer;
use q3_renderer::glimp::SurfaceWindow;

/// The wgpu renderer drawing into `window`, not yet started (the client's
/// `BeginRegistration` runs `R_Init`, which opens the window and makes the
/// device).
pub fn create(window: Box<dyn SurfaceWindow>) -> TrRenderer {
    TrRenderer::with_backend(Box::new(WgpuBackend::new(window)), Box::new(WgpuTessSink::default()))
}
