//! Light flares (`r_flares`, tr_flares.c) on wgpu: the depth test of
//! `RB_TestFlare` and the 2D projection of `RB_RenderFlares`.
//!
//! # The depth test
//!
//! GL reads the depth under each flare with `glReadPixels` in the middle
//! of the frame and turns it back into eye space: the flare is visible
//! unless something is more than 24 units in front of it
//! ([`flare_depth_visible`](q3_renderer::tr_flares::flare_depth_visible)).
//! `Depth24PlusStencil8` cannot be copied out in wgpu, and the
//! multisampled scene depth is not bindable, so the same comparison runs
//! on the GPU instead: for each flare a one-pixel quad over its pixel, at
//! the window depth of the point 24 units in front of it
//! ([`flare_test_depth`]), is depth-tested `Less` (no writes) against the
//! scene depth inside an occlusion query. Any sample passing means
//! visible; the threshold is the GL test's inverse, so the answer is the
//! same up to the depth buffer's precision (with MSAA every sample of the
//! pixel is tested, GL reads the resolved one).
//!
//! The result is read back **synchronously**: the recording so far is
//! submitted, the queries are resolved and mapped, and the CPU waits, as
//! `glReadPixels` makes GL wait. It is one small stall per view that has
//! flares to test, and it keeps the fade (`r_flareFade`) on the same frame
//! as GL. A frame-late readback would avoid the stall but put the
//! fade-in one frame behind and needs the test keyed across frames.

use q3_renderer::TrRenderer;
use q3_renderer::tr_flares::MAX_FLARES;

use crate::frame::{Frame, IDENTITY};
use crate::pipelines::{DrawUniforms, gl_projection_to_wgpu};
use crate::targets::DEPTH_FORMAT;

const SHADER: &str = "
@vertex
fn vs_main(@location(0) p: vec3<f32>) -> @builtin(position) vec4<f32> {
    return vec4<f32>(p, 1.0);
}
";

/// The window depth (0..1, the view's depth range) of the point 24 units
/// in front of a flare at eye-space `eye_z` under `projection`: the scene
/// depth above which `RB_TestFlare` calls the flare visible. Closer than
/// the near plane gives 0.
pub fn flare_test_depth(projection: &[f32; 16], eye_z: f32) -> f32 {
    let pm = projection;
    let z = eye_z as f64 + 24.0;
    let w = pm[11] as f64 * z;
    if w <= 0.0 {
        return 0.0;
    }
    let ndc = (pm[10] as f64 * z + pm[14] as f64) / w;
    (0.5 * ndc + 0.5).clamp(0.0, 1.0) as f32
}

/// `glOrtho( left, right, bottom, top, near, far )`, column-major.
pub fn gl_ortho(left: f32, right: f32, bottom: f32, top: f32, near: f32, far: f32) -> [f32; 16] {
    let mut m = [0.0f32; 16];
    m[0] = 2.0 / (right - left);
    m[5] = 2.0 / (top - bottom);
    m[10] = -2.0 / (far - near);
    m[12] = -(right + left) / (right - left);
    m[13] = -(top + bottom) / (top - bottom);
    m[14] = -(far + near) / (far - near);
    m[15] = 1.0;
    m
}

/// A flare to test: its pixel in GL window coordinates (`y` from the
/// bottom) and the depth it needs to beat.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FlarePoint {
    pub x: i32,
    pub y: i32,
    pub depth: f32,
}

/// The GPU objects of the flare test (one per device and sample count).
pub struct FlareTest {
    samples: u32,
    pipeline: wgpu::RenderPipeline,
    queries: wgpu::QuerySet,
    vertices: wgpu::Buffer,
    resolve: wgpu::Buffer,
    read: wgpu::Buffer,
}

impl FlareTest {
    pub fn new(device: &wgpu::Device, samples: u32) -> FlareTest {
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some("q3 flare test"), source: wgpu::ShaderSource::Wgsl(SHADER.into()) });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("q3 flare test"), bind_group_layouts: &[], immediate_size: 0 });
        let attributes = wgpu::vertex_attr_array![0 => Float32x3];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("q3 flare test"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(wgpu::VertexBufferLayout { array_stride: 12, step_mode: wgpu::VertexStepMode::Vertex, attributes: &attributes })],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState { count: samples, mask: !0, alpha_to_coverage_enabled: false },
            fragment: None,
            multiview_mask: None,
            cache: None,
        });
        let n = MAX_FLARES as u64;
        let queries = device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("q3 flare test"), ty: wgpu::QueryType::Occlusion, count: n as u32 });
        let buffer = |label, size, usage| device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size, usage, mapped_at_creation: false });
        use wgpu::BufferUsages as U;
        FlareTest {
            samples,
            pipeline,
            queries,
            vertices: buffer("q3 flare test quads", n * 6 * 12, U::VERTEX | U::COPY_DST),
            resolve: buffer("q3 flare test resolve", n * 8, U::QUERY_RESOLVE | U::COPY_SRC),
            read: buffer("q3 flare test read", n * 8, U::MAP_READ | U::COPY_DST),
        }
    }

    pub fn samples(&self) -> u32 {
        self.samples
    }

    /// Tests `points` (at most [`MAX_FLARES`]) against the depth in
    /// `depth_view` (`width` x `height`, the scene's), waiting for the
    /// answer: visible or not, in order. `None` if the readback failed.
    pub fn run(&self, device: &wgpu::Device, queue: &wgpu::Queue, depth_view: &wgpu::TextureView, width: u32, height: u32, points: &[FlarePoint]) -> Option<Vec<bool>> {
        let points = &points[..points.len().min(MAX_FLARES)];
        if points.is_empty() {
            return Some(Vec::new());
        }
        let (w, h) = (width as f32, height as f32);
        let mut verts: Vec<[f32; 3]> = Vec::with_capacity(points.len() * 6);
        for p in points {
            // the pixel's square in NDC (wgpu rows count from the top)
            let row = height as i32 - 1 - p.y;
            let (x0, x1) = (p.x as f32 / w * 2.0 - 1.0, (p.x + 1) as f32 / w * 2.0 - 1.0);
            let (y0, y1) = (1.0 - row as f32 / h * 2.0, 1.0 - (row + 1) as f32 / h * 2.0);
            let z = p.depth;
            verts.extend_from_slice(&[[x0, y0, z], [x1, y0, z], [x1, y1, z], [x0, y0, z], [x1, y1, z], [x0, y1, z]]);
        }
        queue.write_buffer(&self.vertices, 0, bytemuck::cast_slice(&verts));

        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("q3 flare test") });
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("q3 flare test"),
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth_view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store }),
                    stencil_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store }),
                }),
                timestamp_writes: None,
                occlusion_query_set: Some(&self.queries),
                multiview_mask: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_vertex_buffer(0, self.vertices.slice(..));
            for i in 0..points.len() as u32 {
                pass.begin_occlusion_query(i);
                pass.draw(i * 6..i * 6 + 6, 0..1);
                pass.end_occlusion_query();
            }
        }
        let n = points.len() as u32;
        encoder.resolve_query_set(&self.queries, 0..n, &self.resolve, 0);
        encoder.copy_buffer_to_buffer(&self.resolve, 0, &self.read, 0, n as u64 * 8);
        queue.submit([encoder.finish()]);

        let (tx, rx) = std::sync::mpsc::channel();
        let slice = self.read.slice(..n as u64 * 8);
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        rx.recv().ok()?.ok()?;
        let data = slice.get_mapped_range().ok()?;
        let counts: &[u64] = bytemuck::cast_slice(&data);
        let visible = counts.iter().map(|&c| c != 0).collect();
        drop(data);
        self.read.unmap();
        Some(visible)
    }
}

/// The projection of `RB_RenderFlares`: identity modelview, `glOrtho` over
/// the view's viewport in window coordinates, no clip plane. Returns what
/// to restore with [`end_flares_2d`].
pub fn begin_flares_2d(tr: &TrRenderer, frame: &mut Frame) -> (DrawUniforms, bool) {
    let vp = &tr.back_end.view_parms;
    let saved = (frame.uniforms_value(), frame.clip_plane);
    let (x, y, w, h) = (vp.viewport_x as f32, vp.viewport_y as f32, vp.viewport_width as f32, vp.viewport_height as f32);
    let projection = gl_projection_to_wgpu(&gl_ortho(x, x + w, y, y + h, -99999.0, 99999.0));
    frame.set_uniforms(DrawUniforms { modelview: IDENTITY, projection, clip_plane: [0.0; 4], emissive: [0.0; 4], to_world: crate::pipelines::WORLD_AXES });
    frame.clip_plane = false;
    saved
}

/// The `glPopMatrix`es of `RB_RenderFlares`.
pub fn end_flares_2d(frame: &mut Frame, saved: (DrawUniforms, bool)) {
    frame.set_uniforms(saved.0);
    frame.clip_plane = saved.1;
}

#[cfg(test)]
mod tests {
    use super::*;
    use q3_renderer::tr_flares::flare_depth_visible;

    fn projection(n: f32, f: f32) -> [f32; 16] {
        let mut m = [0.0f32; 16];
        m[0] = 1.0;
        m[5] = 1.0;
        m[10] = -(f + n) / (f - n);
        m[11] = -1.0;
        m[14] = -2.0 * f * n / (f - n);
        m
    }

    /// The window depth of eye z (`glDepthRange( 0, 1 )`).
    fn depth(pm: &[f32; 16], z: f32) -> f32 {
        0.5 * (pm[10] * z + pm[14]) / (pm[11] * z) + 0.5
    }

    #[test]
    fn threshold_matches_the_gl_test() {
        let pm = projection(4.0, 4096.0);
        for eye_z in [-30.0f32, -100.0, -700.0, -3000.0] {
            let t = flare_test_depth(&pm, eye_z);
            // a scene depth passes the Less test exactly when GL calls it visible
            for scene_z in [eye_z + 10.0, eye_z + 23.0, eye_z + 25.0, eye_z + 60.0, -4096.0] {
                if scene_z > -4.0 {
                    continue;
                }
                let d = depth(&pm, scene_z);
                assert_eq!(t < d, flare_depth_visible(&pm, eye_z, d), "eye {eye_z} scene {scene_z}");
            }
        }
        // within 24 units of the eye nothing can hide it
        assert_eq!(flare_test_depth(&pm, -20.0), 0.0);
    }

    #[test]
    fn ortho_matches_the_2d_one() {
        let m = gl_ortho(0.0, 640.0, 480.0, 0.0, 0.0, 1.0);
        assert_eq!(m, crate::backend::ortho_2d(640.0, 480.0));
    }

    #[test]
    fn gpu_flare_test() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else { return };
        let Ok((device, queue)) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())) else { return };
        for samples in [1, 4] {
            let depth = device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width: 8, height: 8, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: samples,
                dimension: wgpu::TextureDimension::D2,
                format: DEPTH_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            });
            let view = depth.create_view(&Default::default());
            // clear to 0.5
            let mut enc = device.create_command_encoder(&Default::default());
            enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.5), store: wgpu::StoreOp::Store }),
                    stencil_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0), store: wgpu::StoreOp::Store }),
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            queue.submit([enc.finish()]);
            let test = FlareTest::new(&device, samples);
            let pts = [FlarePoint { x: 0, y: 0, depth: 0.4 }, FlarePoint { x: 7, y: 7, depth: 0.6 }, FlarePoint { x: 3, y: 5, depth: 0.5 }];
            assert_eq!(test.run(&device, &queue, &view, 8, 8, &pts), Some(vec![true, false, false]), "x{samples}");
        }
    }
}
