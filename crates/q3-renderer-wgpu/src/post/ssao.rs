//! Screen-space ambient occlusion (`r_ssao`, q3-platform `ssao.rs`
//! `SsaoPass`).
//!
//! Lightmaps only darken corners a map compiler put there, and models get
//! none at all. This pass darkens creases, corners and contact points of
//! everything in the 3D view from its depth buffer.
//!
//! 1. For each pixel the eye-space position is rebuilt from the depth and
//!    the projection ([`DepthReconstruction`]), and the normal from its
//!    screen derivatives. [`SAMPLES`] points of [`kernel`] in the hemisphere
//!    above it, `radius` units out and turned by a 4x4 pixel pattern, are
//!    projected back: each one behind the depth buffer is occluded, faded
//!    out where the occluder is much farther than the radius (no dark halos
//!    around things in front).
//! 2. A depth-aware 4x4 blur removes the pattern, and the result multiplies
//!    the view.
//!
//! Weapon models are drawn with the depth range squeezed into 0..0.3
//! (`RF_DEPTHHACK`) and the sky at depth 1: both are left alone.

use super::SsaoSettings;
use bytemuck::{Pod, Zeroable};

/// The pass's shader.
pub const SSAO_WGSL: &str = include_str!("../shaders/post/ssao.wgsl");

/// ssao.wgsl's `fs_ao` (the hemisphere kernel), which another back end may
/// replace ([`crate::pipelines::ShaderPatch`], `PostChain::set_patches`):
/// it writes the visibility (1 unoccluded) of the pixel `in.pos` in all
/// channels, from the helpers above it (`depth_at`, `eye_pos`, `eye_z`,
/// `skipped`) and the uniforms (`u.off.z` the radius in units, `u.off.w`
/// the intensity).
pub const SSAO_AO_STUB: &str = r#"fn fs_ao(in: VsOut) -> @location(0) vec4<f32> {
	let fc = in.pos.xy;
	let d = depth_at(fc);
	let p = eye_pos(fc, d);
	// derivatives before any branch: they need uniform control flow
	var n = normalize(cross(dpdx(p), dpdy(p)));
	if (dot(n, p) > 0.0) {
		n = -n;
	}
	if (skipped(d)) {
		return vec4<f32>(1.0);
	}
	let radius = u.off.z;
	let q = floor(fc) % vec2<f32>(4.0);
	let a = (q.x * 4.0 + q.y + 0.5) * (6.2831853 / 16.0);
	let r = vec3<f32>(cos(a), sin(a), 0.0);
	var t = r - n * dot(r, n);
	if (dot(t, t) > 1e-4) {
		t = normalize(t);
	} else {
		t = normalize(cross(n, vec3<f32>(0.0, 0.0, 1.0)) + vec3<f32>(1e-3, 0.0, 0.0));
	}
	let b = cross(n, t);
	var occ = 0.0;
	for (var i = 0; i < 16; i++) {
		let k = u.kernel[i].xyz;
		let s = p + (t * k.x + b * k.y + n * k.z) * radius;
		let ndc = vec2<f32>(u.proj.x * s.x + u.off.x * s.z, u.proj.y * s.y + u.off.y * s.z) / -s.z;
		let sfc = u.vp.xy + vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5) * u.vp.zw;
		let sd = depth_at(sfc);
		if (sd < 0.3) {
			continue;
		}
		let sz = eye_z(sd);
		let range = smoothstep(0.0, 1.0, radius / abs(p.z - sz));
		occ += select(0.0, 1.0, sz >= s.z + 0.02 * radius) * range;
	}
	let ao = clamp(1.0 - u.off.w * occ / 16.0, 0.0, 1.0);
	return vec4<f32>(ao, ao, ao, 1.0);
}
"#;

/// Occlusion samples per pixel.
pub const SAMPLES: usize = 16;

/// The hemisphere kernel: unit-hemisphere points around +z, at least 0.15
/// above the plane, closer to the centre for low indexes (more weight on
/// near occluders). A fixed golden-angle spiral, so runs are repeatable.
pub fn kernel() -> [[f32; 3]; SAMPLES] {
    let golden = std::f32::consts::PI * (3. - 5f32.sqrt());
    std::array::from_fn(|i| {
        let u = (i as f32 + 0.5) / SAMPLES as f32;
        let z = 0.15 + 0.85 * (1. - u);
        let r = (1. - z * z).sqrt();
        let (s, c) = (i as f32 * golden).sin_cos();
        let t = (i as f32 + 1.) / SAMPLES as f32;
        let scale = 0.1 + 0.9 * t * t;
        [r * c * scale, r * s * scale, z * scale]
    })
}

/// A GL projection (clip z in -w..w, `R_SetupProjection`) remapped to
/// wgpu's clip z in 0..w: `z' = 0.5 z + 0.5 w`, i.e. row 2 becomes the mean
/// of rows 2 and 3. Column-major, `m[col * 4 + row]`.
pub fn gl_to_wgpu_projection(m: &[f32; 16]) -> [f32; 16] {
    let mut r = *m;
    for col in 0..4 {
        r[col * 4 + 2] = 0.5 * m[col * 4 + 2] + 0.5 * m[col * 4 + 3];
    }
    r
}

/// What the shaders need of a perspective projection to go between window
/// depth and eye space.
///
/// With `m` the projection (column-major, eye space looking down -z, clip
/// z in wgpu's 0..w), `clip.w = -z` and window depth
/// `d = (m[10] z + m[14]) / -z`, so `z = -m[14] / (d + m[10])`. NDC x is
/// `(m[0] x + m[8] z) / -z`, so `x = -z (ndc.x + m[8]) / m[0]`; y likewise
/// with `m[5]`, `m[9]`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DepthReconstruction {
    /// `m[0]`, `m[5]`.
    pub scale: [f32; 2],
    /// `m[8]`, `m[9]`: an off-centre frustum.
    pub offset: [f32; 2],
    /// `m[10]`.
    pub a: f32,
    /// `m[14]`.
    pub b: f32,
}

impl DepthReconstruction {
    /// `None` unless `m` is a perspective projection of the expected form
    /// (`w = -z`): SSAO is then skipped, as in the GL version.
    pub fn from_projection(m: &[f32; 16]) -> Option<DepthReconstruction> {
        let perspective = m[11] == -1.0 && m[3] == 0.0 && m[7] == 0.0 && m[15] == 0.0;
        (perspective && m[0] != 0.0 && m[5] != 0.0 && m[14] != 0.0)
            .then_some(DepthReconstruction { scale: [m[0], m[5]], offset: [m[8], m[9]], a: m[10], b: m[14] })
    }

    /// Eye-space z (negative in front of the eye) at window depth `d`.
    pub fn eye_z(&self, d: f32) -> f32 {
        -self.b / (d + self.a)
    }

    /// The eye-space point at `ndc` (x, y) and window depth `d`.
    pub fn eye_pos(&self, ndc: [f32; 2], d: f32) -> [f32; 3] {
        let z = self.eye_z(d);
        [-z * (ndc[0] + self.offset[0]) / self.scale[0], -z * (ndc[1] + self.offset[1]) / self.scale[1], z]
    }

    /// NDC x, y and window depth of the eye-space point `p`.
    pub fn project(&self, [x, y, z]: [f32; 3]) -> ([f32; 2], f32) {
        let w = -z;
        ([(self.scale[0] * x + self.offset[0] * z) / w, (self.scale[1] * y + self.offset[1] * z) / w], (self.a * z + self.b) / w)
    }
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct SsaoUniforms {
    vp: [f32; 4],
    proj: [f32; 4],
    off: [f32; 4],
    kernel: [[f32; 4]; SAMPLES],
}

pub(super) struct SsaoPass {
    ao_bgl: wgpu::BindGroupLayout,
    blur_bgl: wgpu::BindGroupLayout,
    ao: wgpu::RenderPipeline,
    blur: wgpu::RenderPipeline,
    show: wgpu::RenderPipeline,
    /// The occlusion, frame-sized.
    target: Option<wgpu::TextureView>,
}

impl SsaoPass {
    pub(super) fn new(device: &wgpu::Device, patches: &[crate::pipelines::ShaderPatch]) -> SsaoPass {
        let module = super::module(device, "post ssao", &crate::pipelines::patch_source(SSAO_WGSL, patches));
        let depth = super::texture_entry(1, wgpu::TextureSampleType::Depth);
        let ao_tex = super::texture_entry(2, wgpu::TextureSampleType::Float { filterable: false });
        let (ao_bgl, ao_layout) = super::layout(device, "post ssao", &[super::uniform_entry(0), depth]);
        let (blur_bgl, blur_layout) = super::layout(device, "post ssao blur", &[super::uniform_entry(0), depth, ao_tex]);
        // multiplied onto the view, keeping its alpha
        let multiply = wgpu::BlendState {
            color: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::Src, operation: wgpu::BlendOperation::Add },
            alpha: wgpu::BlendComponent { src_factor: wgpu::BlendFactor::Zero, dst_factor: wgpu::BlendFactor::One, operation: wgpu::BlendOperation::Add },
        };
        let f = super::SCENE_FORMAT;
        SsaoPass {
            ao: super::pipeline(device, "post ssao", &module, "fs_ao", &ao_layout, wgpu::TextureFormat::R8Unorm, None),
            blur: super::pipeline(device, "post ssao blur", &module, "fs_blur", &blur_layout, f, Some(multiply)),
            show: super::pipeline(device, "post ssao show", &module, "fs_blur", &blur_layout, f, None),
            ao_bgl,
            blur_bgl,
            target: None,
        }
    }

    pub(super) fn resize(&mut self, device: &wgpu::Device, w: u32, h: u32) {
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        self.target = Some(super::target(device, "post ssao", (w, h), wgpu::TextureFormat::R8Unorm, usage).1);
    }

    /// Darkens the occluded parts of the view at `vp` of `scene`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn apply(
        &self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        scene: &wgpu::TextureView,
        depth: &wgpu::TextureView,
        vp: [u32; 4],
        proj: &DepthReconstruction,
        s: &SsaoSettings,
    ) {
        let [x, y, w, h] = vp;
        let Some(target) = &self.target else { return };
        if w < 8 || h < 8 || s.intensity <= 0.0 || s.radius <= 0.0 {
            return;
        }
        let k = kernel();
        let mut u = SsaoUniforms {
            vp: [x as f32, y as f32, w as f32, h as f32],
            proj: [proj.scale[0], proj.scale[1], proj.a, proj.b],
            off: [proj.offset[0], proj.offset[1], s.radius, s.intensity],
            kernel: std::array::from_fn(|i| [k[i][0], k[i][1], k[i][2], 0.0]),
        };
        // shown alone, the blur is halved: the overbright of the present
        // pass doubles it again, and anything over half would read as white
        let mut block = super::UniformBlock::new(device);
        let ao_slot = block.push(&u);
        u.off[3] = if s.show { 0.5 } else { 1.0 };
        let blur_slot = block.push(&u);
        let ub = block.finish(device, "post ssao");
        let bg = super::bind_group(device, "post ssao", &self.ao_bgl, &[super::slot(&ub, ao_slot), wgpu::BindingResource::TextureView(depth)]);
        super::draw(encoder, "post ssao", target, Some(vp), &self.ao, &bg);

        let bg = super::bind_group(
            device,
            "post ssao blur",
            &self.blur_bgl,
            &[super::slot(&ub, blur_slot), wgpu::BindingResource::TextureView(depth), wgpu::BindingResource::TextureView(target)],
        );
        super::draw(encoder, "post ssao blur", scene, Some(vp), if s.show { &self.show } else { &self.blur }, &bg);
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    #[test]
    fn kernel_lies_in_the_hemisphere() {
        let k = kernel();
        for (i, [x, y, z]) in k.iter().enumerate() {
            let len = (x * x + y * y + z * z).sqrt();
            assert!(*z > 0.0, "{i}");
            assert!((0.1 - 1e-5..=1.0 + 1e-5).contains(&len), "{i}: {len}");
            // at least 0.15 of its length above the surface
            assert!(*z >= 0.15 * len - 1e-5, "{i}");
        }
        // nearer samples first
        let l = |v: &[f32; 3]| v.iter().map(|c| c * c).sum::<f32>();
        assert!(k.windows(2).all(|w| l(&w[0]) <= l(&w[1]) + 1e-6));
    }

    /// A projection like `R_SetupProjection`'s: znear 4, zfar 2048, 90 x
    /// 73.74 degrees, optionally off-centre (stereo separation).
    pub(crate) fn gl_projection(off_x: f32) -> [f32; 16] {
        let (n, f) = (4.0f32, 2048.0f32);
        let (xmax, ymax) = (n, n * 0.75);
        let mut m = [0.0; 16];
        m[0] = 2.0 * n / (2.0 * xmax);
        m[5] = 2.0 * n / (2.0 * ymax);
        m[8] = off_x;
        m[10] = -(f + n) / (f - n);
        m[11] = -1.0;
        m[14] = -2.0 * f * n / (f - n);
        m
    }

    #[test]
    fn remap_puts_clip_z_in_zero_to_w() {
        let m = gl_to_wgpu_projection(&gl_projection(0.0));
        let r = DepthReconstruction::from_projection(&m).unwrap();
        // the near plane at depth 0, the far plane at 1
        assert!(r.project([0.0, 0.0, -4.0]).1.abs() < 1e-6);
        assert!((r.project([0.0, 0.0, -2048.0]).1 - 1.0).abs() < 1e-5);
    }

    /// Window depth here equals GL's window depth `0.5 ndc_z + 0.5`, so
    /// the weapon and sky thresholds carry over.
    #[test]
    fn remapped_depth_equals_gl_window_depth() {
        let gl = gl_projection(0.0);
        let r = DepthReconstruction::from_projection(&gl_to_wgpu_projection(&gl)).unwrap();
        for z in [-4.5f32, -20.0, -900.0, -2000.0] {
            let gl_d = 0.5 * (gl[10] * z + gl[14]) / -z + 0.5;
            assert!((r.project([0.0, 0.0, z]).1 - gl_d).abs() < 1e-6, "{z}");
        }
    }

    #[test]
    fn eye_space_from_depth_inverts_the_projection() {
        for off in [0.0, 0.05] {
            let r = DepthReconstruction::from_projection(&gl_to_wgpu_projection(&gl_projection(off))).unwrap();
            for p in [[10.0, -5.0, -20.0], [-300.0, 200.0, -900.0], [1.0, 1.0, -4.5]] {
                let (ndc, d) = r.project(p);
                let q = r.eye_pos(ndc, d);
                for i in 0..3 {
                    // f32 depth near the far plane loses digits
                    assert!((q[i] - p[i]).abs() < 2e-3 * p[i].abs().max(1.0), "{p:?} -> {q:?}");
                }
            }
        }
    }

    #[test]
    fn only_perspective_projections_reconstruct() {
        let mut ortho = [0.0f32; 16];
        ortho[0] = 1.0;
        ortho[5] = 1.0;
        ortho[10] = -1.0;
        ortho[15] = 1.0;
        assert!(DepthReconstruction::from_projection(&ortho).is_none());
        assert!(DepthReconstruction::from_projection(&gl_projection(0.0)).is_some());
    }
}
