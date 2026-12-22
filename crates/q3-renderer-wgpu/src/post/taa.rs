//! Temporal antialiasing (`r_taa`, our extension; the wgpu renderer only).
//!
//! The main world view is drawn each frame with its projection shifted by
//! a sub-pixel offset of the Halton(2, 3) sequence ([`jitter`],
//! [`jitter_projection`]), so over [`JITTER_SAMPLES`] frames every pixel
//! sees points spread over its area. [`TaaPass::apply`] then blends the
//! view into a history kept from the frames before:
//!
//! 1. **Reprojection.** Without motion vectors, each pixel's point is
//!    rebuilt from the scene depth and the current *unjittered*
//!    view-projection and projected with the previous one: one matrix,
//!    `prev_vp * inverse(cur_vp)` on (NDC x, y, depth, 1) ([`reprojection`],
//!    made in `f64`; a static camera gives the identity). The sky (depth 1)
//!    sits on the far plane, which Quake III moves every frame (`zFar` from
//!    the visible bounds), so it is reprojected by the rotation alone (a
//!    second matrix without the translation). The history is read there
//!    with a 5-tap Catmull-Rom filter (bilinear blurs a little more every
//!    frame).
//! 2. **Rejection.** History that falls outside the view, or on pixels
//!    the weapon covered last frame (a mask in the history's alpha), is
//!    dropped and the pixel starts again from the current frame.
//! 3. **Clamp.** The history is clipped towards the 3x3 neighbourhood of
//!    the current frame in YCoCg: into its min/max box narrowed by a
//!    variance clip (mean +- [`VARIANCE_GAMMA`] sigma). This is what keeps
//!    moving entities, which reproject as if they were static, from
//!    smearing: a colour that is no longer in the neighbourhood is pulled
//!    back to it.
//! 4. **Blend.** `mix(history, current, w)` with `w = max(1 / (n + 1),
//!    1 - FEEDBACK)` for the `n` frames since the last reset: the first
//!    frames average evenly (a quick start), then an exponential history
//!    of feedback [`FEEDBACK`]. All of it in a space where HDR highlights
//!    are squeezed (the brightest channel `m > 1` goes to `2 - 1 / m`,
//!    reversibly; below 1 nothing changes, so ordinary colours average
//!    exactly) so a single bright sample can't flicker through the clamp.
//!
//! Weapon pixels (`RF_DEPTHHACK`, depth below 0.3, as SSAO tells them) are
//! drawn unjittered by the back end and never take history: they come out
//! as without TAA.
//!
//! The history is reset (the next frame shows the current one alone) when
//! the scene size or the view's rectangle change, when a frame passes
//! without a main world view (menus, `RDF_HYPERSPACE`, `r_taa` off), and
//! when the camera jumps more than [`CUT_DISTANCE`] units (teleports,
//! camera cuts); a new [`PostChain`](super::PostChain) (`vid_restart`) and
//! the back end's `shutdown` (map changes) start without one.
//!
//! The pass reads a copy of the view (it can't sample the scene it writes)
//! and writes two targets at once: the scene, and the next history.

use bytemuck::{Pod, Zeroable};

/// The length of the jitter cycle.
pub const JITTER_SAMPLES: u32 = 16;

/// The weight of the history once it has settled.
pub const FEEDBACK: f32 = 0.9;

/// The variance clip's half-width in standard deviations.
pub const VARIANCE_GAMMA: f32 = 1.25;

/// A view origin moving further than this between two frames is a cut.
pub const CUT_DISTANCE: f32 = 96.0;

/// Element `index` (from 1) of the van der Corput sequence in `base`: the
/// Halton sequence's coordinate for that base, in 0..1.
pub fn halton(mut index: u32, base: u32) -> f32 {
    let (mut f, mut r) = (1.0f64, 0.0f64);
    while index > 0 {
        f /= base as f64;
        r += f * (index % base) as f64;
        index /= base;
    }
    r as f32
}

/// The sub-pixel offset of frame `frame`, in pixels, each coordinate in
/// -0.5..0.5: Halton(2, 3) points 1..=[`JITTER_SAMPLES`], recentred.
/// (Index 0 would be the corner (0, 0) of the pixel.) `x` right, `y` down.
pub fn jitter(frame: u64) -> [f32; 2] {
    let i = (frame % JITTER_SAMPLES as u64) as u32 + 1;
    [halton(i, 2) - 0.5, halton(i, 3) - 0.5]
}

/// A pixel offset `px` (`x` right, `y` down) of a `width` x `height` view
/// in NDC (+y up).
pub fn jitter_ndc(px: [f32; 2], width: u32, height: u32) -> [f32; 2] {
    [2.0 * px[0] / width.max(1) as f32, -2.0 * px[1] / height.max(1) as f32]
}

/// `m` (column-major, `m[col * 4 + row]`) followed by a shift of `ndc` in
/// NDC: clip `x += ndc.x * w`, `y += ndc.y * w`, so every point moves by
/// `ndc` after the divide, whatever the projection.
pub fn jitter_projection(m: &[f32; 16], ndc: [f32; 2]) -> [f32; 16] {
    let mut r = *m;
    for col in 0..4 {
        r[col * 4] += ndc[0] * m[col * 4 + 3];
        r[col * 4 + 1] += ndc[1] * m[col * 4 + 3];
    }
    r
}

/// The column-major product `a * b`.
pub fn mul(a: &[f64; 16], b: &[f64; 16]) -> [f64; 16] {
    std::array::from_fn(|i| {
        let (col, row) = (i / 4, i % 4);
        (0..4).map(|k| a[k * 4 + row] * b[col * 4 + k]).sum()
    })
}

/// The inverse of `m`, by cofactors; `None` if it is singular.
pub fn invert(m: &[f64; 16]) -> Option<[f64; 16]> {
    // element (row, col) of the column-major m
    let e = |r: usize, c: usize| m[c * 4 + r];
    let minor = |r0: usize, c0: usize| {
        let rows: Vec<usize> = (0..4).filter(|&r| r != r0).collect();
        let cols: Vec<usize> = (0..4).filter(|&c| c != c0).collect();
        let x = |i: usize, j: usize| e(rows[i], cols[j]);
        x(0, 0) * (x(1, 1) * x(2, 2) - x(1, 2) * x(2, 1)) - x(0, 1) * (x(1, 0) * x(2, 2) - x(1, 2) * x(2, 0))
            + x(0, 2) * (x(1, 0) * x(2, 1) - x(1, 1) * x(2, 0))
    };
    let cof = |r: usize, c: usize| if (r + c) % 2 == 0 { minor(r, c) } else { -minor(r, c) };
    let det: f64 = (0..4).map(|c| e(0, c) * cof(0, c)).sum();
    if det.abs() < 1e-300 {
        return None;
    }
    // inverse (row, col) = cofactor (col, row) / det
    Some(std::array::from_fn(|i| {
        let (col, row) = (i / 4, i % 4);
        cof(col, row) / det
    }))
}

/// The camera of a main world view, unjittered.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TaaView {
    /// Projection (wgpu clip z, as drawn but without the jitter) times
    /// the world modelview.
    pub view_proj: [f64; 16],
    /// The same without the modelview's translation (for the sky).
    pub view_proj_rot: [f64; 16],
    /// The view origin in world units.
    pub origin: [f32; 3],
    /// The back end's frame counter: a gap means a frame went by without
    /// a main view.
    pub frame: u64,
}

impl TaaView {
    /// The view of `projection` (the wgpu projection, unjittered) and the
    /// world `modelview` (both column-major) at `origin`, in frame `frame`.
    pub fn new(projection: &[f32; 16], modelview: &[f32; 16], origin: [f32; 3], frame: u64) -> TaaView {
        let p = projection.map(f64::from);
        let mv = modelview.map(f64::from);
        let mut rot = mv;
        rot[12] = 0.0;
        rot[13] = 0.0;
        rot[14] = 0.0;
        TaaView { view_proj: mul(&p, &mv), view_proj_rot: mul(&p, &rot), origin, frame }
    }
}

/// The matrix taking (NDC x, y, window depth, 1) of the current view to
/// the clip space of the previous one: `prev * inverse(cur)`. The
/// identity if either is singular (then the history is used in place).
pub fn reprojection(cur: &[f64; 16], prev: &[f64; 16]) -> [f32; 16] {
    match invert(cur) {
        Some(inv) => mul(prev, &inv).map(|v| v as f32),
        None => crate::frame::IDENTITY,
    }
}

/// Where `r` ([`reprojection`]) takes NDC `ndc` at window depth `d`: the
/// previous NDC, or `None` behind the previous eye.
pub fn reproject(r: &[f32; 16], ndc: [f32; 2], d: f32) -> Option<[f32; 2]> {
    let v = [ndc[0], ndc[1], d, 1.0];
    let c: [f32; 4] = std::array::from_fn(|row| (0..4).map(|k| r[k * 4 + row] * v[k]).sum());
    (c[3] > 0.0).then(|| [c[0] / c[3], c[1] / c[3]])
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct TaaUniforms {
    /// The view: x, y, w, h in pixels.
    vp: [f32; 4],
    /// 1 / scene width, 1 / scene height, the weight of the current
    /// frame, 1 if there is history.
    params: [f32; 4],
    /// Scene width, height, the variance clip's gamma, unused.
    size: [f32; 4],
    reproj: [f32; 16],
    reproj_sky: [f32; 16],
}

/// What a frame's history state was made for.
#[derive(Clone, Copy, PartialEq)]
struct Last {
    view: TaaView,
    vp: [u32; 4],
}

/// The pass and its history (per scene size).
pub(super) struct TaaPass {
    bgl: wgpu::BindGroupLayout,
    pipeline: wgpu::RenderPipeline,
    /// The scene size the textures are made for.
    size: (u32, u32),
    /// The copy of the view the pass reads.
    current: Option<(wgpu::Texture, wgpu::TextureView)>,
    /// Ping-pong histories: `history[read]` is last frame's.
    history: Option<[(wgpu::Texture, wgpu::TextureView); 2]>,
    read: usize,
    /// Frames accumulated since the last reset.
    frames: u32,
    last: Option<Last>,
    /// The motion texture bound when there is none: 1x1, zero.
    no_motion: wgpu::TextureView,
}

impl TaaPass {
    pub(super) fn new(device: &wgpu::Device) -> TaaPass {
        let module = super::module(device, "post taa", include_str!("../shaders/post/taa.wgsl"));
        let float = wgpu::TextureSampleType::Float { filterable: true };
        let (bgl, layout) = super::layout(
            device,
            "post taa",
            &[
                super::uniform_entry(0),
                super::texture_entry(1, float),
                super::texture_entry(2, float),
                super::texture_entry(3, wgpu::TextureSampleType::Depth),
                super::sampler_entry(4),
                super::texture_entry(5, wgpu::TextureSampleType::Float { filterable: false }),
            ],
        );
        let target = Some(wgpu::ColorTargetState { format: super::SCENE_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("post taa"),
            layout: Some(&layout),
            vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[] },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("fs_main"), compilation_options: Default::default(), targets: &[target.clone(), target] }),
            multiview_mask: None,
            cache: None,
        });
        let no_motion = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("post taa no motion"),
                size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: crate::motion::MOTION_FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        TaaPass { bgl, pipeline, size: (0, 0), current: None, history: None, read: 0, frames: 0, last: None, no_motion }
    }

    /// Forgets the history: the next frame starts again.
    pub(super) fn reset(&mut self) {
        self.frames = 0;
        self.last = None;
    }

    /// The textures for a `w` x `h` scene; a new size resets the history.
    fn resize(&mut self, device: &wgpu::Device, w: u32, h: u32) {
        if self.size == (w, h) && self.current.is_some() {
            return;
        }
        use wgpu::TextureUsages as U;
        self.size = (w, h);
        self.current = Some(super::target(device, "post taa current", (w, h), super::SCENE_FORMAT, U::TEXTURE_BINDING | U::COPY_DST));
        let usage = U::RENDER_ATTACHMENT | U::TEXTURE_BINDING;
        self.history = Some(std::array::from_fn(|i| super::target(device, if i == 0 { "post taa history 0" } else { "post taa history 1" }, (w, h), super::SCENE_FORMAT, usage)));
        self.read = 0;
        self.reset();
    }

    /// True if the history of `last` carries over to `view` at `vp`.
    fn continues(last: &Last, view: &TaaView, vp: [u32; 4]) -> bool {
        let d: f32 = (0..3).map(|i| (view.origin[i] - last.view.origin[i]).powi(2)).sum::<f32>().sqrt();
        last.vp == vp && view.frame == last.view.frame + 1 && d <= CUT_DISTANCE
    }

    /// Blends the view at `vp` of `scene` with its history, in place, and
    /// keeps the result as the next history. `depth` is the scene depth
    /// (as for [`super::PostChain::apply_view`]), `sampler` bilinear.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn apply(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        sampler: &wgpu::Sampler,
        scene: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        vp: [u32; 4],
        view: &TaaView,
        motion: Option<&wgpu::TextureView>,
    ) {
        let size = scene.texture().size();
        self.resize(device, size.width, size.height);
        if !self.last.is_some_and(|l| Self::continues(&l, view, vp)) {
            self.frames = 0;
        }
        let (reproj, reproj_sky) = match &self.last {
            Some(l) if self.frames > 0 => (reprojection(&view.view_proj, &l.view.view_proj), reprojection(&view.view_proj_rot, &l.view.view_proj_rot)),
            _ => (crate::frame::IDENTITY, crate::frame::IDENTITY),
        };
        let weight = (1.0 / (self.frames as f32 + 1.0)).max(1.0 - FEEDBACK);
        let u = TaaUniforms {
            vp: vp.map(|v| v as f32),
            params: [1.0 / size.width as f32, 1.0 / size.height as f32, weight, if self.frames > 0 { 1.0 } else { 0.0 }],
            size: [size.width as f32, size.height as f32, VARIANCE_GAMMA, 0.0],
            reproj,
            reproj_sky,
        };
        let (Some((current_tex, current)), Some(history)) = (&self.current, &self.history) else { return };
        let [x, y, w, h] = vp;
        let region = wgpu::Origin3d { x, y, z: 0 };
        encoder.copy_texture_to_texture(
            wgpu::TexelCopyTextureInfo { texture: scene.texture(), mip_level: 0, origin: region, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyTextureInfo { texture: current_tex, mip_level: 0, origin: region, aspect: wgpu::TextureAspect::All },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        let (read, write) = (&history[self.read].1, &history[1 - self.read].1);
        let ub = super::uniforms(device, "post taa", &u);
        let bg = super::bind_group(
            device,
            "post taa",
            &self.bgl,
            &[
                ub.as_entire_binding(),
                wgpu::BindingResource::TextureView(current),
                wgpu::BindingResource::TextureView(read),
                wgpu::BindingResource::TextureView(depth),
                wgpu::BindingResource::Sampler(sampler),
                wgpu::BindingResource::TextureView(motion.unwrap_or(&self.no_motion)),
            ],
        );
        let attachment = |view| {
            Some(wgpu::RenderPassColorAttachment { view, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store } })
        };
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("post taa"),
                color_attachments: &[attachment(scene), attachment(write)],
                ..Default::default()
            });
            pass.set_viewport(x as f32, y as f32, w as f32, h as f32, 0.0, 1.0);
            pass.set_scissor_rect(x, y, w, h);
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &bg, &[]);
            pass.draw(0..3, 0..1);
        }
        self.read = 1 - self.read;
        self.frames = self.frames.saturating_add(1);
        self.last = Some(Last { view: *view, vp });
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::post::gl_to_wgpu_projection;
    use crate::post::ssao::tests::gl_projection;

    #[test]
    fn halton_is_the_radical_inverse() {
        let b2: Vec<f32> = (1..=8).map(|i| halton(i, 2)).collect();
        assert_eq!(b2, [0.5, 0.25, 0.75, 0.125, 0.625, 0.375, 0.875, 0.0625]);
        let b3: Vec<f32> = (1..=6).map(|i| halton(i, 3)).collect();
        let want = [1.0 / 3.0, 2.0 / 3.0, 1.0 / 9.0, 4.0 / 9.0, 7.0 / 9.0, 2.0 / 9.0];
        for (a, b) in b3.iter().zip(want) {
            assert!((a - b).abs() < 1e-6, "{a} {b}");
        }
    }

    /// The cycle stays inside the pixel, repeats, has distinct points, and
    /// averages to about the centre.
    #[test]
    fn jitter_cycle_covers_the_pixel() {
        let pts: Vec<[f32; 2]> = (0..JITTER_SAMPLES as u64).map(jitter).collect();
        for p in &pts {
            assert!(p.iter().all(|v| (-0.5..0.5).contains(v)), "{p:?}");
        }
        assert_eq!(jitter(0), jitter(JITTER_SAMPLES as u64));
        for i in 0..pts.len() {
            for j in 0..i {
                assert_ne!(pts[i], pts[j]);
            }
        }
        let mean = pts.iter().fold([0.0; 2], |a, p| [a[0] + p[0], a[1] + p[1]]).map(|v| v / pts.len() as f32);
        assert!(mean.iter().all(|v| v.abs() < 0.05), "{mean:?}");
        // every quarter of the pixel gets about a quarter of the points
        // (x halves exactly: base 2)
        for qx in [false, true] {
            assert_eq!(pts.iter().filter(|p| (p[0] >= 0.0) == qx).count(), 8);
            for qy in [false, true] {
                let n = pts.iter().filter(|p| (p[0] >= 0.0) == qx && (p[1] >= 0.0) == qy).count();
                assert!((3..=5).contains(&n), "{qx} {qy}: {n}");
            }
        }
    }

    /// The jittered projection moves every projected point by the offset,
    /// and the largest offset is exactly half a pixel in NDC (1 / size).
    #[test]
    fn jitter_moves_points_by_at_most_half_a_pixel() {
        let (w, h) = (640u32, 480u32);
        let m = gl_to_wgpu_projection(&gl_projection(0.0));
        let project = |m: &[f32; 16], p: [f32; 4]| -> [f32; 3] {
            let c: [f32; 4] = std::array::from_fn(|row| (0..4).map(|k| m[k * 4 + row] * p[k]).sum());
            [c[0] / c[3], c[1] / c[3], c[2] / c[3]]
        };
        let half = jitter_ndc([0.5, 0.5], w, h);
        assert_eq!(half, [1.0 / w as f32, -1.0 / h as f32]);
        for frame in 0..JITTER_SAMPLES as u64 {
            let px = jitter(frame);
            let ndc = jitter_ndc(px, w, h);
            assert!(ndc[0].abs() <= 1.0 / w as f32 && ndc[1].abs() <= 1.0 / h as f32);
            let j = jitter_projection(&m, ndc);
            for p in [[10.0, -5.0, -20.0, 1.0], [-300.0, 200.0, -900.0, 1.0], [1.0, 1.0, -4.5, 1.0]] {
                let (a, b) = (project(&m, p), project(&j, p));
                assert!((b[0] - a[0] - ndc[0]).abs() < 1e-5 && (b[1] - a[1] - ndc[1]).abs() < 1e-5, "{a:?} {b:?}");
                // depth untouched
                assert!((b[2] - a[2]).abs() < 1e-6);
                // in pixels: x right, y down
                let dx = (b[0] - a[0]) * w as f32 / 2.0;
                let dy = -(b[1] - a[1]) * h as f32 / 2.0;
                assert!((dx - px[0]).abs() < 2e-3 && (dy - px[1]).abs() < 2e-3, "{dx} {dy} {px:?}");
            }
        }
    }

    #[test]
    fn inverse_times_matrix_is_the_identity() {
        let m = gl_to_wgpu_projection(&gl_projection(0.03)).map(f64::from);
        let mv = [0.0, 0.0, -1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 120.0, -40.0, 900.0, 1.0];
        let vp = mul(&m, &mv);
        let i = mul(&invert(&vp).unwrap(), &vp);
        for (k, v) in i.iter().enumerate() {
            let want = if k % 5 == 0 { 1.0 } else { 0.0 };
            assert!((v - want).abs() < 1e-9, "{k}: {v}");
        }
        assert!(invert(&[0.0; 16]).is_none());
    }

    /// A Quake III view at `origin` looking along +x (`R_RotateForViewer`:
    /// eye x = -world y, eye y = world z, eye z = -world x).
    pub(crate) fn view_at(origin: [f32; 3], frame: u64) -> TaaView {
        let mut mv = [0.0f32; 16];
        // columns: world x -> eye (0, 0, -1), world y -> (-1, 0, 0), world z -> (0, 1, 0)
        mv[2] = -1.0;
        mv[4] = -1.0;
        mv[9] = 1.0;
        mv[12] = origin[1];
        mv[13] = -origin[2];
        mv[14] = origin[0];
        mv[15] = 1.0;
        TaaView::new(&gl_to_wgpu_projection(&gl_projection(0.0)), &mv, origin, frame)
    }

    #[test]
    fn a_static_camera_reprojects_in_place() {
        let v = view_at([100.0, -250.0, 40.0], 7);
        let r = reprojection(&v.view_proj, &v.view_proj);
        for (k, x) in r.iter().enumerate() {
            let want = if k % 5 == 0 { 1.0 } else { 0.0 };
            assert!((x - want).abs() < 1e-5, "{k}: {x}");
        }
        for (ndc, d) in [([0.0, 0.0], 0.5), ([-0.9, 0.7], 0.99), ([0.3, -0.2], 0.31)] {
            let p = reproject(&r, ndc, d).unwrap();
            assert!((p[0] - ndc[0]).abs() < 1e-5 && (p[1] - ndc[1]).abs() < 1e-5, "{p:?}");
        }
    }

    /// The camera steps 10 units to its left (world +y). The point 200
    /// units straight ahead of it was 10 units left of the old camera's
    /// axis (eye x = -10): NDC x = -m[0] * 10 / 200 in the previous frame.
    #[test]
    fn a_sideways_step_shifts_by_the_parallax() {
        let prev = view_at([0.0, 0.0, 0.0], 1);
        let cur = view_at([0.0, 10.0, 0.0], 2);
        let r = reprojection(&cur.view_proj, &prev.view_proj);
        let proj = gl_to_wgpu_projection(&gl_projection(0.0));
        // window depth of a point 200 units ahead
        let d = (proj[10] * -200.0 + proj[14]) / 200.0;
        let p = reproject(&r, [0.0, 0.0], d).unwrap();
        let want = -proj[0] * 10.0 / 200.0;
        assert!((p[0] - want).abs() < 1e-4, "{p:?} {want}");
        assert!(p[1].abs() < 1e-5);
        // the sky reprojects by the rotation alone: in place
        let rs = reprojection(&cur.view_proj_rot, &prev.view_proj_rot);
        let s = reproject(&rs, [0.4, -0.3], 1.0).unwrap();
        assert!((s[0] - 0.4).abs() < 1e-5 && (s[1] + 0.3).abs() < 1e-5, "{s:?}");
    }
}
