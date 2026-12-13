//! The offscreen targets a frame is drawn into: what the GL back end gets
//! from the window's back buffer (or `r_fbo`'s scene buffer in
//! q3-platform `scene.rs`). The scene is HDR ([`SCENE_FORMAT`], so
//! overbright and additive stages are not clipped until the present), with
//! `Depth24PlusStencil8`, multisampled with `r_ext_multisample` and
//! resolved into the single-sampled scene texture at the end of every
//! render pass.

use crate::pipelines::TargetFormats;
use crate::post::SCENE_FORMAT;

/// The depth/stencil format (`PIXELFORMAT: Z(24-bit) stencil(8-bits)`).
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth24PlusStencil8;

/// The single-sampled copy of a multisampled depth for post-processing.
pub const RESOLVED_DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// The format of the frame read back for screenshots (the present pass
/// draws into it as into the surface).
pub const READBACK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// The largest sample count up to `requested` (`r_ext_multisample`) that
/// the scene's colour and depth formats both support; 1 for 0 or 1.
/// Counts other than WebGPU's guaranteed 4 are the adapter's own and are
/// valid only with `TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES`, which the
/// device requests where the adapter has it (else `r_ext_multisample 2`
/// made every scene texture and pipeline invalid).
pub fn sample_count(adapter: &wgpu::Adapter, requested: i32) -> u32 {
    let specific = adapter.features().contains(wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES);
    let color = adapter.get_texture_format_features(SCENE_FORMAT).flags;
    let depth = adapter.get_texture_format_features(DEPTH_FORMAT).flags;
    [16, 8, 4, 2]
        .into_iter()
        .filter(|&n| specific || n == 4)
        .find(|&n| n <= requested.max(1) as u32 && color.sample_count_supported(n) && depth.sample_count_supported(n))
        .unwrap_or(1)
}

fn texture(device: &wgpu::Device, label: &str, (w, h): (u32, u32), format: wgpu::TextureFormat, samples: u32, usage: wgpu::TextureUsages) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: samples,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}

/// The frame's targets, `vid_width` x `vid_height`.
pub struct SceneTargets {
    pub width: u32,
    pub height: u32,
    pub samples: u32,
    /// The resolved scene colour: single-sampled, readable as a texture
    /// (post-processing and the present pass) and a render attachment.
    pub color: wgpu::Texture,
    pub color_view: wgpu::TextureView,
    /// The multisampled colour drawn into, resolved into `color`.
    pub msaa_view: Option<wgpu::TextureView>,
    /// The depth/stencil drawn with (multisampled like the colour).
    pub depth: wgpu::Texture,
    pub depth_view: wgpu::TextureView,
    /// The scene depth as a texture for post-processing, single-sampled:
    /// without multisampling the drawn depth itself (`DepthOnly`), with it
    /// a [`RESOLVED_DEPTH_FORMAT`] texture that [`MsaaPost::resolve_depth`]
    /// fills with sample 0 of `depth` (wgpu can't resolve depth).
    pub depth_sample_view: wgpu::TextureView,
    /// With multisampling: `depth` as a multisampled texture binding
    /// (`DepthOnly`), the source of [`MsaaPost::resolve_depth`].
    pub depth_msaa_binding: Option<wgpu::TextureView>,
    _depth_resolved: Option<wgpu::Texture>,
    /// The final frame in [`READBACK_FORMAT`] for screenshots, made on
    /// first use.
    pub readback: Option<(wgpu::Texture, wgpu::TextureView)>,
}

impl SceneTargets {
    pub fn new(device: &wgpu::Device, width: u32, height: u32, samples: u32) -> SceneTargets {
        use wgpu::TextureUsages as U;
        let size = (width.max(1), height.max(1));
        let color = texture(device, "q3 scene", size, SCENE_FORMAT, 1, U::RENDER_ATTACHMENT | U::TEXTURE_BINDING | U::COPY_SRC);
        let color_view = color.create_view(&Default::default());
        let msaa_view = (samples > 1)
            .then(|| texture(device, "q3 scene msaa", size, SCENE_FORMAT, samples, U::RENDER_ATTACHMENT).create_view(&Default::default()));
        let depth = texture(device, "q3 depth", size, DEPTH_FORMAT, samples, U::RENDER_ATTACHMENT | U::TEXTURE_BINDING);
        let depth_view = depth.create_view(&Default::default());
        let depth_only = wgpu::TextureViewDescriptor { aspect: wgpu::TextureAspect::DepthOnly, ..Default::default() };
        let (depth_sample_view, depth_msaa_binding, depth_resolved) = if samples > 1 {
            let t = texture(device, "q3 depth resolved", size, RESOLVED_DEPTH_FORMAT, 1, U::RENDER_ATTACHMENT | U::TEXTURE_BINDING);
            (t.create_view(&Default::default()), Some(depth.create_view(&depth_only)), Some(t))
        } else {
            (depth.create_view(&depth_only), None, None)
        };
        SceneTargets {
            width: size.0,
            height: size.1,
            samples,
            color,
            color_view,
            msaa_view,
            depth,
            depth_view,
            depth_sample_view,
            depth_msaa_binding,
            _depth_resolved: depth_resolved,
            readback: None,
        }
    }

    /// The formats the stage pipelines are built for.
    pub fn formats(&self) -> TargetFormats {
        TargetFormats { color: SCENE_FORMAT, sample_count: self.samples, depth: Some(DEPTH_FORMAT) }
    }

    /// The colour attachment of a scene pass: the multisampled target
    /// resolving into the scene, or the scene itself.
    pub fn color_attachment(&self, load: wgpu::LoadOp<wgpu::Color>) -> wgpu::RenderPassColorAttachment<'_> {
        let (view, resolve_target) = match &self.msaa_view {
            Some(m) => (m, Some(&self.color_view)),
            None => (&self.color_view, None),
        };
        wgpu::RenderPassColorAttachment { view, depth_slice: None, resolve_target, ops: wgpu::Operations { load, store: wgpu::StoreOp::Store } }
    }

    /// The readback target, made on first use.
    pub fn readback(&mut self, device: &wgpu::Device) -> &(wgpu::Texture, wgpu::TextureView) {
        let size = (self.width, self.height);
        self.readback.get_or_insert_with(|| {
            let t = texture(device, "q3 readback", size, READBACK_FORMAT, 1, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);
            let v = t.create_view(&Default::default());
            (t, v)
        })
    }
}

/// The post-processing of a multisampled scene (not in Quake III; for
/// `r_ssao` and `r_bloom` with `r_ext_multisample`), around
/// `PostChain::apply_view`, which works on the resolved scene:
///
/// - [`MsaaPost::resolve_depth`]: wgpu resolves only colour, so a
///   fullscreen triangle writes `frag_depth` from sample 0 of
///   [`SceneTargets::depth_msaa_binding`] into
///   [`SceneTargets::depth_sample_view`]. Sample 0 rather than an average
///   or the minimum: it is a depth that was really drawn, so the weapon's
///   squeezed range and the sky's 1.0 stay recognisable at edges.
/// - [`MsaaPost::restore_color`]: the next scene pass loads the
///   multisampled colour and resolves it over the scene again, which would
///   undo the post-processing; so the processed view is written back into
///   every sample. (The GL version instead draws the rest of the frame
///   into the resolved buffer, `SceneTarget::resolve` in q3-platform; here
///   that would need a second set of pipelines.)
pub struct MsaaPost {
    depth_bgl: wgpu::BindGroupLayout,
    depth: wgpu::RenderPipeline,
    color_bgl: wgpu::BindGroupLayout,
    color: wgpu::RenderPipeline,
}

/// The fullscreen triangle of [`MsaaPost`]'s passes.
const MSAA_POST_VS: &str = "
@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
	let p = vec2<f32>(f32((i << 1u) & 2u), f32(i & 2u));
	return vec4<f32>(p * 2.0 - 1.0, 0.0, 1.0);
}
";

const DEPTH_RESOLVE_FS: &str = "
@group(0) @binding(0) var depth_ms: texture_depth_multisampled_2d;

@fragment
fn fs_main(@builtin(position) pos: vec4<f32>) -> @builtin(frag_depth) f32 {
	return textureLoad(depth_ms, vec2<i32>(pos.xy), 0);
}
";

const MSAA_RESTORE_FS: &str = "
@group(0) @binding(0) var scene: texture_2d<f32>;

@fragment
fn fs_main(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
	return textureLoad(scene, vec2<i32>(pos.xy), 0);
}
";

impl MsaaPost {
    /// The passes for a scene of `samples` (> 1) samples.
    pub fn new(device: &wgpu::Device, samples: u32) -> MsaaPost {
        let module = |label: &str, fs: &str| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor { label: Some(label), source: wgpu::ShaderSource::Wgsl(format!("{MSAA_POST_VS}{fs}").into()) })
        };
        let layout = |label: &str, sample_type: wgpu::TextureSampleType, multisampled: bool| {
            let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type, view_dimension: wgpu::TextureViewDimension::D2, multisampled },
                    count: None,
                }],
            });
            let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some(label), bind_group_layouts: &[Some(&bgl)], immediate_size: 0 });
            (bgl, pl)
        };
        let pipeline = |label: &str, pl: &wgpu::PipelineLayout, fs: &str, depth: Option<wgpu::DepthStencilState>, color: &[Option<wgpu::ColorTargetState>], count: u32| {
            let module = module(label, fs);
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(pl),
                vertex: wgpu::VertexState { module: &module, entry_point: Some("vs_main"), compilation_options: Default::default(), buffers: &[] },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: depth,
                multisample: wgpu::MultisampleState { count, ..Default::default() },
                fragment: Some(wgpu::FragmentState { module: &module, entry_point: Some("fs_main"), compilation_options: Default::default(), targets: color }),
                multiview_mask: None,
                cache: None,
            })
        };
        let (depth_bgl, depth_pl) = layout("q3 depth resolve", wgpu::TextureSampleType::Depth, true);
        let write_depth = wgpu::DepthStencilState {
            format: RESOLVED_DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Always),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        };
        let depth = pipeline("q3 depth resolve", &depth_pl, DEPTH_RESOLVE_FS, Some(write_depth), &[], 1);
        let (color_bgl, color_pl) = layout("q3 msaa restore", wgpu::TextureSampleType::Float { filterable: false }, false);
        let target = [Some(wgpu::ColorTargetState { format: SCENE_FORMAT, blend: None, write_mask: wgpu::ColorWrites::ALL })];
        let color = pipeline("q3 msaa restore", &color_pl, MSAA_RESTORE_FS, None, &target, samples);
        MsaaPost { depth_bgl, depth, color_bgl, color }
    }

    /// Copies sample 0 of the multisampled depth of `t` inside `viewport`
    /// (`[x, y, w, h]`, top left origin) into its single-sampled depth.
    pub fn resolve_depth(&self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, t: &SceneTargets, viewport: [u32; 4]) {
        let Some(src) = &t.depth_msaa_binding else { return };
        let depth = wgpu::RenderPassDepthStencilAttachment {
            view: &t.depth_sample_view,
            depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store }),
            stencil_ops: None,
        };
        let desc = wgpu::RenderPassDescriptor { label: Some("q3 depth resolve"), depth_stencil_attachment: Some(depth), ..Default::default() };
        fullscreen(device, encoder, &desc, &self.depth, &self.depth_bgl, src, viewport);
    }

    /// Writes the resolved scene of `t` inside `viewport` back into every
    /// sample of its multisampled colour.
    pub fn restore_color(&self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, t: &SceneTargets, viewport: [u32; 4]) {
        let Some(msaa) = &t.msaa_view else { return };
        let color = wgpu::RenderPassColorAttachment {
            view: msaa,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
        };
        let desc = wgpu::RenderPassDescriptor { label: Some("q3 msaa restore"), color_attachments: &[Some(color)], ..Default::default() };
        fullscreen(device, encoder, &desc, &self.color, &self.color_bgl, &t.color_view, viewport);
    }
}

/// One triangle of `pipeline` reading `src` in a pass of `desc`, inside
/// `[x, y, w, h]`.
fn fullscreen(
    device: &wgpu::Device,
    encoder: &mut wgpu::CommandEncoder,
    desc: &wgpu::RenderPassDescriptor,
    pipeline: &wgpu::RenderPipeline,
    bgl: &wgpu::BindGroupLayout,
    src: &wgpu::TextureView,
    [x, y, w, h]: [u32; 4],
) {
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: desc.label,
        layout: bgl,
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src) }],
    });
    let mut pass = encoder.begin_render_pass(desc);
    pass.set_viewport(x as f32, y as f32, w as f32, h as f32, 0.0, 1.0);
    pass.set_scissor_rect(x, y, w, h);
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &group, &[]);
    pass.draw(0..3, 0..1);
}

/// `width * height` RGBA rows (top row first) cut to the GL rectangle
/// `x, y, w, h` (`y` from the bottom) as `glReadPixels( GL_RGB )` returns
/// it: RGB, bottom row first. Pixels outside the frame are black.
pub fn rgb_bottom_up(rgba: &[u8], width: u32, height: u32, x: i32, y: i32, w: i32, h: i32) -> Vec<u8> {
    let (w, h) = (w.max(0) as usize, h.max(0) as usize);
    let mut out = vec![0u8; w * h * 3];
    for row in 0..h {
        let gl_row = y + row as i32;
        if gl_row < 0 || gl_row >= height as i32 {
            continue;
        }
        let src_row = (height as i32 - 1 - gl_row) as usize;
        for col in 0..w {
            let sx = x + col as i32;
            if sx < 0 || sx >= width as i32 {
                continue;
            }
            let s = (src_row * width as usize + sx as usize) * 4;
            let d = (row * w + col) * 3;
            out[d..d + 3].copy_from_slice(&rgba[s..s + 3]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The depth resolve and colour restore of a 4x multisampled scene
    /// validate (skipped without an adapter).
    #[test]
    fn msaa_post_passes_validate() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else { return };
        let Ok((device, queue)) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())) else { return };
        let samples = sample_count(&adapter, 4);
        if samples < 2 {
            return;
        }
        let t = SceneTargets::new(&device, 64, 48, samples);
        let post = MsaaPost::new(&device, samples);
        let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
        let mut encoder = device.create_command_encoder(&Default::default());
        post.resolve_depth(&device, &mut encoder, &t, [8, 4, 40, 30]);
        post.restore_color(&device, &mut encoder, &t, [8, 4, 40, 30]);
        queue.submit([encoder.finish()]);
        device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        assert!(pollster::block_on(scope.pop()).is_none());
    }

    /// Every `r_ext_multisample` gets a sample count the device accepts
    /// (2 and 8 were the adapter's own and failed validation without
    /// `TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES`); skipped without an
    /// adapter.
    #[test]
    fn every_multisample_setting_validates() {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle());
        let Ok(adapter) = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())) else { return };
        // the device as Gpu::new asks for it
        let features = adapter.features() & wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES;
        let desc = wgpu::DeviceDescriptor { required_features: features, ..Default::default() };
        let Ok((device, _queue)) = pollster::block_on(adapter.request_device(&desc)) else { return };
        for requested in [0, 2, 4, 8, 16] {
            let samples = sample_count(&adapter, requested);
            let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
            let _t = SceneTargets::new(&device, 64, 48, samples);
            if samples > 1 {
                let _post = MsaaPost::new(&device, samples);
            }
            assert!(pollster::block_on(scope.pop()).is_none(), "r_ext_multisample {requested}: {samples} samples");
        }
    }

    #[test]
    fn readback_rows_bottom_up() {
        // 2x2: top row red, green; bottom row blue, white
        let rgba = [255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255];
        assert_eq!(rgb_bottom_up(&rgba, 2, 2, 0, 0, 2, 2), [0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 255, 0]);
        // the top right pixel alone
        assert_eq!(rgb_bottom_up(&rgba, 2, 2, 1, 1, 1, 1), [0, 255, 0]);
        // outside is black
        assert_eq!(rgb_bottom_up(&rgba, 2, 2, 1, 1, 2, 1), [0, 255, 0, 0, 0, 0]);
    }
}
