//! [`WgpuBackend`]: the [`Backend`] of the wgpu renderer, running the
//! render commands (`RB_ExecuteRenderCommands`, `tr_backend.c`).

use q3_common::common::Common;
use q3_common::error::Q3Result;
use q3_common::fatal_error;
use q3_renderer::glimp::{PresentParams, SurfaceWindow};
use q3_renderer::tr_image::UploadPlan;
use q3_renderer::{Backend, Image, ImageIndex, RenderCommand, TrRenderer};
use q3_shared::com_printf;

use crate::device::Gpu;
use crate::pipelines::{PipelineCache, PolygonOffset};
use crate::textures::Textures;

/// The color each frame is cleared to (M0: nothing is drawn yet).
const CLEAR_COLOR: wgpu::Color = wgpu::Color { r: 0.0, g: 0.05, b: 0.25, a: 1.0 };

/// Copies `s` into a NUL-terminated `glConfig` string.
fn copy_config_string(dst: &mut [u8], s: &str) {
    let n = s.len().min(dst.len().saturating_sub(1));
    dst[..n].copy_from_slice(&s.as_bytes()[..n]);
    dst[n..].fill(0);
}

/// The wgpu back end.
pub struct WgpuBackend {
    window: Box<dyn SurfaceWindow>,
    /// The device, between [`Backend::init`] and a shutdown that destroys
    /// the window.
    gpu: Option<Gpu>,
    pipelines: Option<PipelineCache>,
    textures: Textures,
    present: PresentParams,
}

impl WgpuBackend {
    /// A back end for `window`, which [`Backend::init`] opens.
    pub fn new(window: Box<dyn SurfaceWindow>) -> WgpuBackend {
        WgpuBackend { window, gpu: None, pipelines: None, textures: Textures::default(), present: PresentParams::default() }
    }

    /// `R_SetColorMappings`' presentation settings, for the present pass.
    pub fn present_params(&self) -> PresentParams {
        self.present
    }

    /// `RB_SwapBuffers` / `GLimp_EndFrame`: follows drawable resizes and
    /// `r_swapInterval`, then presents the frame.
    ///
    /// M0: the frame is only cleared.
    fn swap_buffers(&mut self, tr: &mut TrRenderer) {
        let (w, h) = self.window.drawable_size();
        let Some(gpu) = &mut self.gpu else { return };
        gpu.update(w, h, tr.cvars.r_swap_interval.integer());
        let Some(frame) = gpu.acquire() else { return };
        let view = frame.texture.create_view(&wgpu::TextureViewDescriptor::default());
        let mut encoder = gpu.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("q3 frame") });
        {
            let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("q3 clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(CLEAR_COLOR), store: wgpu::StoreOp::Store },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
        }
        gpu.queue.submit([encoder.finish()]);
        gpu.present(frame);
    }
}

impl Backend for WgpuBackend {
    /// `GLimp_Init` / `InitOpenGL`: the window for `r_mode` (falling back
    /// to mode 3 windowed), the device, and `glConfig`.
    fn init(&mut self, tr: &mut TrRenderer, com: &mut Common) -> Q3Result<()> {
        com_printf!("Initializing wgpu subsystem\n");
        let mut started = None;
        for (m, fullscreen) in tr.glimp_mode_attempts() {
            let Some((vm, aspect)) = tr.glimp_video_mode(com, m, fullscreen) else { continue };
            if let Some((ctx, handle)) = self.window.set_mode(vm) {
                started = Some((m, ctx, handle, aspect));
                break;
            }
            com_printf!("...failed to set mode {}\n", m);
        }
        let Some((mode, ctx, handle, mode_aspect)) = started else {
            fatal_error!("GLimp_Init() - could not open the window");
        };
        tr.glimp_fill_config(com, mode, &ctx, mode_aspect);

        let interval = tr.cvars.r_swap_interval.integer();
        tr.cvars.r_swap_interval.set_modified(false);
        let gpu = match Gpu::new(handle, ctx.width.max(1) as u32, ctx.height.max(1) as u32, interval) {
            Ok(gpu) => gpu,
            Err(e) => fatal_error!("GLimp_Init() - wgpu: {}", e),
        };
        let info = gpu.adapter.get_info();
        let c = &mut tr.gl_config;
        copy_config_string(&mut c.vendor_string, &format!("wgpu ({:?})", info.backend));
        copy_config_string(&mut c.renderer_string, &info.name);
        copy_config_string(&mut c.version_string, &format!("wgpu 30 {} {}", info.driver, info.driver_info).trim_end().to_string());
        copy_config_string(&mut c.extensions_string, "");
        c.max_texture_size = gpu.device.limits().max_texture_dimension_2d.min(i32::MAX as u32) as i32;
        // two texture units: lightmaps go to the second (multitexture
        // collapse), the stage iterators blend them in a shader
        c.max_active_textures = 2;
        c.texture_env_add_available = (tr.cvars.r_ext_texture_env_add.integer() != 0) as i32;
        // the present pass applies gamma and overbright to the drawable
        c.device_supports_gamma = 1;
        com_printf!("...using {} ({:?})\n", info.name, info.backend);

        let offset = PolygonOffset { factor: tr.cvars.r_offset_factor.value(), units: tr.cvars.r_offset_units.value() };
        self.pipelines = Some(PipelineCache::new(&gpu.device, offset));
        self.gpu = Some(gpu);
        Ok(())
    }

    fn upload_image(&mut self, index: ImageIndex, image: &Image, plan: &UploadPlan) {
        let Some(gpu) = &self.gpu else { return };
        self.textures.upload(&gpu.device, &gpu.queue, index, image, plan);
    }

    fn update_image(&mut self, index: ImageIndex, width: i32, height: i32, rgba: &[u8]) {
        let Some(gpu) = &self.gpu else { return };
        self.textures.update(&gpu.device, &gpu.queue, index, width, height, rgba);
    }

    /// `RB_ExecuteRenderCommands`.
    fn execute(&mut self, tr: &mut TrRenderer, _com: &mut Common, cmds: &[RenderCommand]) -> Q3Result<()> {
        for cmd in cmds {
            match cmd {
                // TODO: RB_SetColor
                RenderCommand::SetColor { .. } => {}
                // TODO: RB_StretchPic through the tess sink
                RenderCommand::StretchPic { .. } => {}
                // TODO: RB_DrawSurfs (RB_RenderDrawSurfList through the tess sink)
                RenderCommand::DrawSurfs { .. } => {}
                // TODO: RB_DrawBuffer (the clear of the frame)
                RenderCommand::DrawBuffer { .. } => {}
                RenderCommand::SwapBuffers => self.swap_buffers(tr),
                // TODO: RB_TakeScreenshotCmd (read the frame back)
                RenderCommand::Screenshot { .. } => {}
            }
        }
        Ok(())
    }

    fn set_present(&mut self, params: PresentParams) {
        self.present = params;
    }

    /// `RE_Shutdown`: the textures go (`R_DeleteTextures`); with
    /// `destroy_window` the device and the window too (`GLimp_Shutdown`).
    fn shutdown(&mut self, destroy_window: bool) {
        self.textures.clear();
        if destroy_window {
            self.pipelines = None;
            self.gpu = None;
            self.window.shutdown(true);
        }
    }
}
