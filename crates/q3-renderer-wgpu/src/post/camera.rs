//! The camera's own effects on the main world view (our extension): depth
//! of field (`r_dof`), motion blur (`r_motionBlur`), and the lens's
//! chromatic aberration (`r_chromaticAberration`), vignette (`r_vignette`)
//! and film grain (`r_filmGrain`).
//!
//! They run after TAA ([`super::PostChain::apply_camera`]), so the TAA
//! history stays sharp, and before the 2D, so the HUD stays sharp too.
//! Each pass copies the view's rectangle of the scene aside and draws
//! from the copy back into it.
//!
//! - **Depth of field**: autofocus on what is under the crosshair (the
//!   mean eye distance of five pixels at the view's centre). The blur's
//!   radius in pixels grows with `|1 - focus / distance|` up to
//!   [`DOF_MAX_RADIUS`]·`r_dof` (at 1080 lines; scaled with the view's
//!   height). Gathered from [`DOF_TAPS`] taps on a Vogel disk, each
//!   counted only if its own blur reaches the pixel, so a sharp thing in
//!   front of a blurred background doesn't smear into it. The weapon is
//!   left sharp and doesn't blur into the rest.
//! - **Motion blur**: of the camera's motion. Each pixel is reprojected
//!   into the previous frame's camera through the depth (as TAA does,
//!   rotation alone for the sky); the screen motion is scaled to a
//!   shutter of `r_motionBlur`/60 s of game time over the frame's game
//!   time, capped at [`MOTION_MAX`] of the view's height, and
//!   [`MOTION_TAPS`] taps are averaged along it. The weapon moves with the
//!   camera and is neither blurred nor smeared in. A camera cut (a jump of
//!   more than TAA's `CUT_DISTANCE`, or a frame without a main view)
//!   skips the blur for a frame.
//! - **Lens**: red and blue sampled `r_chromaticAberration` pixels
//!   outwards and inwards at the corners (in proportion to the distance
//!   from the centre), darkened towards the corners by up to `r_vignette`,
//!   and a per-frame multiplicative noise of `r_filmGrain`.

use super::{CameraSettings, DepthReconstruction, TaaView};
use bytemuck::{Pod, Zeroable};

/// The largest depth of field blur radius in pixels at `r_dof 1`, at
/// 1080 lines.
pub const DOF_MAX_RADIUS: f32 = 8.0;
/// Taps of the depth of field gather.
pub const DOF_TAPS: u32 = 24;
/// The longest motion blur, as a fraction of the view's height.
pub const MOTION_MAX: f32 = 0.05;
/// Taps of the motion blur.
pub const MOTION_TAPS: u32 = 8;

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct CameraUniforms {
    /// Current (NDC, depth) to the previous frame's clip space; the same
    /// for the sky (rotation alone).
    reproj: [f32; 16],
    reproj_sky: [f32; 16],
    vp: [f32; 4],
    proj: [f32; 4],
    /// Off-centre terms, size of the scene texture.
    off: [f32; 4],
    /// Depth of field: blur radius scale and cap in pixels.
    dof: [f32; 4],
    /// Motion blur: scale (0: none), cap in pixels.
    motion: [f32; 4],
    /// Vignette, grain, chromatic aberration in pixels, the frame's seed.
    lens: [f32; 4],
}

pub(super) struct CameraPass {
    bgl: wgpu::BindGroupLayout,
    dof: wgpu::RenderPipeline,
    motion: wgpu::RenderPipeline,
    lens: wgpu::RenderPipeline,
    /// The copy of the scene the passes read, scene-sized.
    copy: Option<(wgpu::Texture, wgpu::TextureView)>,
    /// The previous main view and its game time.
    prev: Option<(TaaView, i32)>,
    seed: u32,
}

impl CameraPass {
    pub(super) fn new(device: &wgpu::Device) -> CameraPass {
        let module = super::module(device, "post camera", include_str!("../shaders/post/camera.wgsl"));
        let (bgl, layout) = super::layout(
            device,
            "post camera",
            &[super::uniform_entry(0), super::texture_entry(1, wgpu::TextureSampleType::Depth), super::float_texture_entry(2), super::sampler_entry(3)],
        );
        let f = super::SCENE_FORMAT;
        CameraPass {
            dof: super::pipeline(device, "post dof", &module, "fs_dof", &layout, f, None),
            motion: super::pipeline(device, "post motion blur", &module, "fs_motion", &layout, f, None),
            lens: super::pipeline(device, "post lens", &module, "fs_lens", &layout, f, None),
            bgl,
            copy: None,
            prev: None,
            seed: 0,
        }
    }

    pub(super) fn resize(&mut self, device: &wgpu::Device, w: u32, h: u32) {
        let usage = wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST;
        self.copy = Some(super::target(device, "post camera copy", (w, h), super::SCENE_FORMAT, usage));
    }

    /// The camera's effects on the main view at `vp` of `scene`. `view`:
    /// the view's camera and game time in milliseconds.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn apply(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        sampler: &wgpu::Sampler,
        scene: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        vp: [u32; 4],
        proj: &DepthReconstruction,
        view: (&TaaView, i32),
        s: &CameraSettings,
    ) {
        let prev = self.prev.replace((*view.0, view.1));
        let [x, y, w, h] = vp;
        let Some((copy_tex, copy)) = &self.copy else { return };
        if w < 8 || h < 8 {
            return;
        }
        // the motion since the previous main view, unless there's a cut
        let (cur, time) = view;
        let mut motion = 0.0;
        let (mut reproj, mut reproj_sky) = (crate::frame::IDENTITY, crate::frame::IDENTITY);
        if let Some((p, t)) = prev
            && s.motion_blur > 0.0
            && cur.frame == p.frame + 1
            && time > t
        {
            let moved: f32 = (0..3).map(|i| (cur.origin[i] - p.origin[i]).powi(2)).sum::<f32>().sqrt();
            if moved <= super::taa::CUT_DISTANCE {
                motion = (s.motion_blur * 1000.0 / 60.0 / (time - t) as f32).min(1.0);
                reproj = super::taa::reprojection(&cur.view_proj, &p.view_proj);
                reproj_sky = super::taa::reprojection(&cur.view_proj_rot, &p.view_proj_rot);
            }
        }
        self.seed = self.seed.wrapping_add(1);
        let scale = h as f32 / 1080.0;
        let size = scene.texture().size();
        let u = CameraUniforms {
            reproj,
            reproj_sky,
            vp: [x as f32, y as f32, w as f32, h as f32],
            proj: [proj.scale[0], proj.scale[1], proj.a, proj.b],
            off: [proj.offset[0], proj.offset[1], size.width as f32, size.height as f32],
            dof: [1.5 * DOF_MAX_RADIUS * s.dof * scale, DOF_MAX_RADIUS * s.dof * scale, 0.0, 0.0],
            motion: [motion, MOTION_MAX * h as f32, 0.0, 0.0],
            lens: [s.vignette, s.grain, s.chromatic * scale, (self.seed % 1024) as f32],
        };
        let ub = super::uniforms(device, "post camera", &u);
        let tv = wgpu::BindingResource::TextureView;
        let bg = super::bind_group(device, "post camera", &self.bgl, &[ub.as_entire_binding(), tv(depth), tv(copy), wgpu::BindingResource::Sampler(sampler)]);
        let passes = [(s.dof > 0.0, &self.dof, "post dof"), (motion > 0.0, &self.motion, "post motion blur"), (s.lens(), &self.lens, "post lens")];
        for (_, pipeline, label) in passes.iter().filter(|p| p.0) {
            let region = wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 };
            let origin = wgpu::Origin3d { x, y, z: 0 };
            encoder.copy_texture_to_texture(
                wgpu::TexelCopyTextureInfo { texture: scene.texture(), mip_level: 0, origin, aspect: wgpu::TextureAspect::All },
                wgpu::TexelCopyTextureInfo { texture: copy_tex, mip_level: 0, origin, aspect: wgpu::TextureAspect::All },
                region,
            );
            super::draw(encoder, label, scene, Some(vp), pipeline, &bg);
        }
    }

    /// Forgets the previous view (a map change).
    pub(super) fn reset(&mut self) {
        self.prev = None;
    }
}

/// The depth of field's blur radius in pixels for an eye distance `z`
/// with the focus at `focus`, as the shader computes it (`scale` and
/// `cap` from [`CameraUniforms::dof`]).
pub fn circle_of_confusion(z: f32, focus: f32, scale: f32, cap: f32) -> f32 {
    (scale * (1.0 - focus / z).abs()).min(cap)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_focus_is_sharp_and_blur_grows_away_from_it() {
        let (s, cap) = (12.0, 8.0);
        assert_eq!(circle_of_confusion(300.0, 300.0, s, cap), 0.0);
        assert!(circle_of_confusion(600.0, 300.0, s, cap) < circle_of_confusion(3000.0, 300.0, s, cap));
        assert!(circle_of_confusion(3000.0, 300.0, s, cap) <= cap);
        // nearer than the focus blurs too
        assert!(circle_of_confusion(100.0, 300.0, s, cap) > 1.0);
    }
}
