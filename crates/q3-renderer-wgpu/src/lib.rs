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
//! - [`sky`]: `RB_StageIteratorSky` (the outer box and cloud layers).
//! - [`shadows`]: the stencil shadows of `r_shadows 2`
//!   (`RB_ShadowTessEnd`, `RB_ShadowFinish`).
//! - [`flares`]: the depth test and projection of `RB_RenderFlares`.
//! - [`frame`]: the recording of a frame the two share.
//! - [`lighting`], [`normalmap`]: the modern lighting (our extension, off
//!   by default): per-pixel dlights, generated normal maps, the static
//!   bump and specular, drawn by `shaders/lit.wgsl`.
//! - [`shadowmap`]: the sun shadows cast by models (our extension, off by
//!   default), drawn by `shaders/shadow.wgsl`.
//! - [`reflect`]: the reflective surfaces of a view, the mask of the
//!   screen-space reflections (our extension, off by default).
//! - [`volumetric`]: the world's sun map, for the volumetric light (our
//!   extension, off by default).
//! - [`targets`]: the offscreen scene targets.
//! - [`post`]: post-processing and the present pass.
//!
//! Not drawn: `r_measureOverdraw` (it counts overdraw in the stencil
//! buffer, which the wgpu frame does not keep per pixel).

pub mod backend;
pub mod device;
pub mod dlightshadow;
pub mod flares;
pub mod frame;
pub mod lighting;
pub mod motion;
pub mod normalmap;
pub mod pipelines;
pub mod post;
pub mod probes;
pub mod reflect;
pub mod shadowmap;
pub mod shadows;
pub mod sky;
pub mod stage;
pub mod targets;
pub mod textures;
pub mod view_stage;
pub mod volumetric;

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
