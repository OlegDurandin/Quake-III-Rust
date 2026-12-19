//! A pass of another back end over the main world view (our extension):
//! what `q3-renderer-next` draws into the scene after the view and before
//! the wgpu post-processing (SSAO, bloom, TAA), with the scene depth, the
//! view's matrices, its dynamic lights and the world's fog volumes.
//! Installed with [`crate::WgpuBackend::set_view_stage`]; without one
//! nothing is drawn.

/// A dynamic light of the view (`dlight_t`), in world space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewLight {
    pub origin: [f32; 3],
    pub radius: f32,
    /// 0..1 per channel.
    pub color: [f32; 3],
    pub additive: bool,
}

/// A fog volume of the world (`fog_t`): its box and `fogParms`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewFog {
    pub mins: [f32; 3],
    pub maxs: [f32; 3],
    pub color: [f32; 3],
    /// The distance at which the fog is opaque.
    pub depth_for_opaque: f32,
}

/// The view a stage draws over.
pub struct ViewFrame<'a> {
    /// The scene colour (`SCENE_FORMAT`): load it and blend into it.
    pub scene: &'a wgpu::TextureView,
    /// The scene depth (single-sampled), wgpu window depth.
    pub depth: &'a wgpu::TextureView,
    /// The view's rectangle in the scene, pixels: x, y, w, h.
    pub viewport: [u32; 4],
    /// The projection (wgpu clip z, unjittered) and the world modelview,
    /// column-major.
    pub projection: [f32; 16],
    pub view: [f32; 16],
    pub lights: &'a [ViewLight],
    pub fogs: &'a [ViewFog],
}

/// A pass over the main world view.
pub trait ViewStage {
    fn apply(&mut self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, frame: &ViewFrame);
}
