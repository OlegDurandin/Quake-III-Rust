//! The front end side of the render command queue and frame begin/end.
//! Port of `tr_cmds.c`. Group C. No SMP: issuing the commands runs the
//! back end on this thread.

use q3_client::refapi::StereoFrame;
use q3_common::common::Common;
use q3_common::error::Q3Result;
use q3_common::fatal_error;
use q3_shared::com_printf;

use crate::qgl::{
    GL_ALWAYS, GL_BACK, GL_BACK_LEFT, GL_BACK_RIGHT, GL_FRONT, GL_INCR, GL_KEEP, GL_NO_ERROR,
    GL_STENCIL_TEST,
};
use crate::{
    BackEndCounters, BackEndData, FrontEndCounters, MAX_RENDER_COMMANDS, RenderCommand, TrRenderer,
};

/// The sizes of the C command structs in the retail (32-bit) build, which
/// [`TrRenderer::r_get_command_buffer`] charges against
/// [`MAX_RENDER_COMMANDS`].
pub mod cmd_size {
    /// `int commandId`: also the end-of-list marker.
    pub const END_OF_LIST: usize = 4;
    /// `setColorCommand_t`: id + 4 floats.
    pub const SET_COLOR: usize = 20;
    /// `stretchPicCommand_t`: id + shader pointer + 8 floats.
    pub const STRETCH_PIC: usize = 40;
    /// `drawSurfsCommand_t`: id + `trRefdef_t` (408) + `viewParms_t` (492)
    /// + pointer + count.
    pub const DRAW_SURFS: usize = 912;
    /// `drawBufferCommand_t`: id + buffer.
    pub const DRAW_BUFFER: usize = 8;
    /// `swapBuffersCommand_t`: id.
    pub const SWAP_BUFFERS: usize = 4;
    /// `screenshotCommand_t`: id + x, y, width, height + name pointer + jpeg.
    pub const SCREENSHOT: usize = 28;
}

/// The C size of a queued command.
pub fn command_size(cmd: &RenderCommand) -> usize {
    match cmd {
        RenderCommand::SetColor { .. } => cmd_size::SET_COLOR,
        RenderCommand::StretchPic { .. } => cmd_size::STRETCH_PIC,
        RenderCommand::DrawSurfs { .. } => cmd_size::DRAW_SURFS,
        RenderCommand::DrawBuffer { .. } => cmd_size::DRAW_BUFFER,
        RenderCommand::SwapBuffers => cmd_size::SWAP_BUFFERS,
        RenderCommand::Screenshot { .. } => cmd_size::SCREENSHOT,
    }
}

impl TrRenderer {
    /// `R_PerformanceCounters`: prints the `r_speeds` counters and clears
    /// them.
    fn r_performance_counters(&mut self) {
        let speeds = self.cvars.r_speeds.integer();
        if speeds != 0 {
            let be = &self.back_end.pc;
            let pc = &self.tr.pc;
            match speeds {
                1 => {
                    let pixels = (self.gl_config.vid_width * self.gl_config.vid_height) as f32;
                    com_printf!(
                        "{}/{} shaders/surfs {} leafs {} verts {}/{} tris {:.2} mtex {:.2} dc\n",
                        be.c_shaders,
                        be.c_surfaces,
                        pc.c_leafs,
                        be.c_vertexes,
                        be.c_indexes / 3,
                        be.c_total_indexes / 3,
                        self.r_sum_of_used_images() as f32 / 1_000_000.0,
                        be.c_over_draw / pixels
                    );
                }
                2 => {
                    com_printf!(
                        "(patch) {} sin {} sclip  {} sout {} bin {} bclip {} bout\n",
                        pc.c_sphere_cull_patch_in,
                        pc.c_sphere_cull_patch_clip,
                        pc.c_sphere_cull_patch_out,
                        pc.c_box_cull_patch_in,
                        pc.c_box_cull_patch_clip,
                        pc.c_box_cull_patch_out
                    );
                    com_printf!(
                        "(md3) {} sin {} sclip  {} sout {} bin {} bclip {} bout\n",
                        pc.c_sphere_cull_md3_in,
                        pc.c_sphere_cull_md3_clip,
                        pc.c_sphere_cull_md3_out,
                        pc.c_box_cull_md3_in,
                        pc.c_box_cull_md3_clip,
                        pc.c_box_cull_md3_out
                    );
                }
                3 => com_printf!("viewcluster: {}\n", self.tr.view_cluster),
                4 => {
                    if be.c_dlight_vertexes != 0 {
                        com_printf!(
                            "dlight srf:{}  culled:{}  verts:{}  tris:{}\n",
                            pc.c_dlight_surfaces,
                            pc.c_dlight_surfaces_culled,
                            be.c_dlight_vertexes,
                            be.c_dlight_indexes / 3
                        );
                    }
                }
                5 => com_printf!("zFar: {:.0}\n", self.tr.view_parms.z_far),
                6 => com_printf!(
                    "flare adds:{} tests:{} renders:{}\n",
                    be.c_flare_adds,
                    be.c_flare_tests,
                    be.c_flare_renders
                ),
                _ => {}
            }
        }
        // cleared even if they aren't printed (the back end sets msec when
        // it runs, after this)
        self.tr.pc = FrontEndCounters::default();
        self.back_end.pc = BackEndCounters::default();
    }

    /// `R_InitCommandBuffers`: allocates `back_end_data` (`max_polys`,
    /// `max_polyverts`). There is no render thread: `smpActive` stays off.
    pub fn r_init_command_buffers(&mut self) {
        self.gl_config.smp_active = 0;
        if self.cvars.r_smp.integer() != 0 {
            com_printf!("Trying SMP acceleration...\n");
            com_printf!("...failed.\n");
        }
        self.back_end_data = BackEndData::new(self.max_polys, self.max_polyverts);
    }

    /// `R_ShutdownCommandBuffers`: drops any queued commands.
    pub fn r_shutdown_command_buffers(&mut self) {
        self.gl_config.smp_active = 0;
        self.back_end_data.commands.cmds.clear();
        self.back_end_data.commands.used = 0;
    }

    /// `R_IssueRenderCommands`: runs the queued commands through the back
    /// end (`rb_execute_render_commands`) and clears the queue.
    pub fn r_issue_render_commands(
        &mut self,
        com: &mut Common,
        run_performance_counters: bool,
    ) -> Q3Result<()> {
        // clear it out, in case this is a sync and not a buffer flip
        self.back_end_data.commands.used = 0;

        // the back end is idle, so its counters can be looked at
        if run_performance_counters {
            self.r_performance_counters();
        }

        // actually start the commands going
        let result = if self.cvars.r_skip_back_end.integer() == 0 {
            if self.has_backend {
                self.r_execute_backend_commands(com)
            } else {
                self.rb_execute_render_commands(com)
            }
        } else {
            Ok(())
        };
        self.back_end_data.commands.cmds.clear();
        result
    }

    /// `RB_ExecuteRenderCommands` with a [`Backend`](crate::Backend) (our
    /// extension): hands it the queued commands, timed into
    /// `backEnd.pc.msec` as the GL back end does. Like
    /// `rb_execute_render_commands` the queue is left in place.
    fn r_execute_backend_commands(&mut self, com: &mut Common) -> Q3Result<()> {
        let t1 = self.milliseconds();
        let cmds = std::mem::take(&mut self.back_end_data.commands.cmds);
        let result = self.with_backend_mut(|b, tr| b.execute(tr, com, &cmds)).unwrap_or(Ok(()));
        // keep anything queued while running (nothing should be)
        let mut cmds = cmds;
        cmds.append(&mut self.back_end_data.commands.cmds);
        self.back_end_data.commands.cmds = cmds;
        self.back_end.pc.msec = self.milliseconds() - t1;
        result
    }

    /// `R_SyncRenderThread`: flushes the queue (if registered) before the
    /// front end touches GL state (texture uploads etc.).
    pub fn r_sync_render_thread(&mut self, com: &mut Common) -> Q3Result<()> {
        if !self.tr.registered {
            return Ok(());
        }
        self.r_issue_render_commands(com, false)
    }

    /// `R_GetCommandBufferReserved`: queues `cmd` if it fits in the frame's
    /// budget with `reserved` bytes to spare (plus the end-of-list marker).
    pub fn r_get_command_buffer_reserved(&mut self, cmd: RenderCommand, reserved: usize) -> bool {
        let bytes = command_size(&cmd);
        let list = &mut self.back_end_data.commands;
        // always leave room for the end of list command
        if list.used + bytes + cmd_size::END_OF_LIST + reserved > MAX_RENDER_COMMANDS {
            // out of room: just start dropping commands
            return false;
        }
        list.used += bytes;
        list.cmds.push(cmd);
        true
    }

    /// `R_GetCommandBuffer`: queues `cmd`; false if the frame's command
    /// budget (`MAX_RENDER_COMMANDS` C bytes) is used up.
    ///
    /// ioq3 fix: room for the swap buffers command is always kept, so a
    /// frame with too many commands still ends with a swap.
    pub fn r_get_command_buffer(&mut self, cmd: RenderCommand) -> bool {
        self.r_get_command_buffer_reserved(cmd, cmd_size::SWAP_BUFFERS)
    }

    /// `R_AddDrawSurfCmd`: queues drawing of
    /// `back_end_data.draw_surfs[first_draw_surf..][..num_draw_surfs]` with
    /// the current `tr.refdef` / `tr.view_parms`.
    pub fn r_add_draw_surf_cmd(&mut self, first_draw_surf: usize, num_draw_surfs: usize) {
        self.r_get_command_buffer(RenderCommand::DrawSurfs {
            refdef: Box::new(self.tr.refdef),
            view_parms: Box::new(self.tr.view_parms),
            first_draw_surf,
            num_draw_surfs,
        });
    }

    /// `RE_SetColor`: `None` = white.
    pub fn re_set_color(&mut self, rgba: Option<[f32; 4]>) {
        if !self.tr.registered {
            return;
        }
        let color = rgba.unwrap_or([1.0; 4]);
        self.r_get_command_buffer(RenderCommand::SetColor { color });
    }

    /// `RE_StretchPic`.
    #[allow(clippy::too_many_arguments)]
    pub fn re_stretch_pic(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        s1: f32,
        t1: f32,
        s2: f32,
        t2: f32,
        h_shader: i32,
    ) {
        if !self.tr.registered {
            return;
        }
        // like C, the shader is looked up only if the command fits
        let list = &self.back_end_data.commands;
        if list.used + cmd_size::STRETCH_PIC + cmd_size::END_OF_LIST + cmd_size::SWAP_BUFFERS
            > MAX_RENDER_COMMANDS
        {
            return;
        }
        let shader = self.r_get_shader_by_handle(h_shader);
        self.r_get_command_buffer(RenderCommand::StretchPic {
            shader,
            x,
            y,
            w,
            h,
            s1,
            t1,
            s2,
            t2,
        });
    }

    /// `RE_BeginFrame`: applies changed cvars (texture mode, gamma,
    /// overdraw, swap interval, draw buffer), checks GL errors (ERR_FATAL)
    /// and queues the draw buffer command. With stereo it is called twice
    /// per `RE_EndFrame`.
    ///
    /// `r_swapInterval` changes are applied here through
    /// [`GlWindow::set_swap_interval`](crate::GlWindow::set_swap_interval)
    /// (the Win32 `GLimp_EndFrame` did it before the swap).
    pub fn re_begin_frame(&mut self, com: &mut Common, stereo: StereoFrame) -> Q3Result<()> {
        if !self.tr.registered {
            return Ok(());
        }
        self.gl_state.finish_called = false;
        // our extension: a new r_quality sets its cvars
        crate::quality::apply(&mut com.cvars);

        self.tr.frame_count += 1;
        self.tr.frame_scene_num = 0;

        // overdraw measurement
        let overdraw = self.cvars.r_measure_overdraw.clone();
        if overdraw.integer() != 0 {
            if self.gl_config.stencil_bits < 4 {
                com_printf!(
                    "Warning: not enough stencil bits to measure overdraw: {}\n",
                    self.gl_config.stencil_bits
                );
                com.cvars.set("r_measureOverdraw", "0");
            } else if self.cvars.r_shadows.integer() == 2 {
                com_printf!(
                    "Warning: stencil shadows and overdraw measurement are mutually exclusive\n"
                );
                com.cvars.set("r_measureOverdraw", "0");
            } else if let Some(gl) = self.gl.clone() {
                // (TODO for a backend: no overdraw measurement yet)
                self.r_sync_render_thread(com)?;
                // SAFETY: the renderer's context is current.
                unsafe {
                    gl.enable(GL_STENCIL_TEST);
                    gl.stencil_mask(!0);
                    gl.clear_stencil(0);
                    gl.stencil_func(GL_ALWAYS, 0, !0);
                    gl.stencil_op(GL_KEEP, GL_INCR, GL_INCR);
                }
            }
            overdraw.set_modified(false);
        } else {
            // only reached if it was on and is now off
            if overdraw.modified() {
                self.r_sync_render_thread(com)?;
                if let Some(gl) = self.gl.clone() {
                    // SAFETY: the renderer's context is current.
                    unsafe { gl.disable(GL_STENCIL_TEST) };
                }
            }
            overdraw.set_modified(false);
        }

        // texture mode
        if self.cvars.r_texture_mode.modified() {
            self.r_sync_render_thread(com)?;
            let mode = self.cvars.r_texture_mode.string().clone();
            self.gl_texture_mode(&mode);
            self.cvars.r_texture_mode.set_modified(false);
        }

        // gamma
        if self.cvars.r_gamma.modified() || self.cvars.r_tonemap.modified() {
            self.cvars.r_gamma.set_modified(false);
            self.cvars.r_tonemap.set_modified(false);
            self.r_sync_render_thread(com)?;
            self.r_set_color_mappings(com);
        }

        // vsync
        if self.cvars.r_swap_interval.modified() {
            self.cvars.r_swap_interval.set_modified(false);
            if self.gl_config.stereo_enabled == 0 {
                let interval = self.cvars.r_swap_interval.integer();
                self.window.set_swap_interval(interval);
            }
        }

        // check for errors
        if self.cvars.r_ignore_gl_errors.integer() == 0 {
            self.r_sync_render_thread(com)?;
            // (a backend has no GL errors to check)
            if let Some(gl) = self.gl.clone() {
                // SAFETY: the renderer's context is current.
                let err = unsafe { gl.get_error() };
                if err != GL_NO_ERROR {
                    fatal_error!("RE_BeginFrame() - glGetError() failed (0x{:x})!\n", err);
                }
            }
        }

        // draw buffer
        let buffer = if self.gl_config.stereo_enabled != 0 {
            match stereo {
                StereoFrame::Left => GL_BACK_LEFT,
                StereoFrame::Right => GL_BACK_RIGHT,
                StereoFrame::Center => fatal_error!(
                    "RE_BeginFrame: Stereo is enabled, but stereoFrame was {}",
                    stereo_frame_num(stereo)
                ),
            }
        } else {
            if stereo != StereoFrame::Center {
                fatal_error!(
                    "RE_BeginFrame: Stereo is disabled, but stereoFrame was {}",
                    stereo_frame_num(stereo)
                );
            }
            if self
                .cvars
                .r_draw_buffer
                .string()
                .eq_ignore_ascii_case("GL_FRONT")
            {
                GL_FRONT
            } else {
                GL_BACK
            }
        };
        self.r_get_command_buffer(RenderCommand::DrawBuffer { buffer });
        Ok(())
    }

    /// `RE_EndFrame`: queues the swap, issues the frame's commands and
    /// returns `(frontEndMsec, backEndMsec)` (zeros if not registered, as
    /// C leaves its outputs untouched).
    pub fn re_end_frame(&mut self, com: &mut Common) -> Q3Result<(i32, i32)> {
        if !self.tr.registered {
            return Ok((0, 0));
        }
        if !self.r_get_command_buffer_reserved(RenderCommand::SwapBuffers, 0) {
            return Ok((0, 0));
        }

        self.r_issue_render_commands(com, true)?;

        // start the next frame's back end data
        self.r_toggle_smp_frame();

        let front = self.tr.front_end_msec;
        self.tr.front_end_msec = 0;
        let back = self.back_end.pc.msec;
        self.back_end.pc.msec = 0;
        Ok((front, back))
    }
}

/// `stereoFrame_t` as C prints it.
fn stereo_frame_num(s: StereoFrame) -> i32 {
    match s {
        StereoFrame::Center => 0,
        StereoFrame::Left => 1,
        StereoFrame::Right => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::glimp::{ContextInfo, GlWindow, VideoMode};

    struct NoWindow;
    impl GlWindow for NoWindow {
        fn set_mode(&mut self, _mode: VideoMode) -> Option<ContextInfo> {
            None
        }
        fn drawable_size(&self) -> (i32, i32) {
            (0, 0)
        }
        fn get_proc_address(&self, _name: &str) -> *const std::ffi::c_void {
            std::ptr::null()
        }
        fn swap_buffers(&mut self) {}
        fn shutdown(&mut self, _destroy_window: bool) {}
    }

    #[test]
    fn command_list_overflow_keeps_room_for_swap() {
        let mut r = TrRenderer::new(Box::new(NoWindow));
        r.tr.registered = true;
        let mut queued = 0;
        while r.r_get_command_buffer(RenderCommand::SetColor { color: [1.0; 4] }) {
            queued += 1;
        }
        // C: used + 20 + 4 (+ 4 reserved) <= 0x40000
        assert_eq!(queued, (MAX_RENDER_COMMANDS - 8) / cmd_size::SET_COLOR);
        assert_eq!(r.back_end_data.commands.cmds.len(), queued);
        assert_eq!(r.back_end_data.commands.used, queued * cmd_size::SET_COLOR);
        // the swap still fits
        assert!(r.r_get_command_buffer_reserved(RenderCommand::SwapBuffers, 0));

        // a new frame starts empty
        r.r_toggle_smp_frame();
        assert!(r.back_end_data.commands.cmds.is_empty());
        assert_eq!(r.back_end_data.commands.used, 0);

        // RE_SetColor: None is white; nothing is queued unregistered
        r.re_set_color(None);
        assert_eq!(
            r.back_end_data.commands.cmds,
            vec![RenderCommand::SetColor { color: [1.0; 4] }]
        );
        r.tr.registered = false;
        r.re_set_color(Some([0.5; 4]));
        assert_eq!(r.back_end_data.commands.cmds.len(), 1);
    }

    #[test]
    fn draw_surf_commands_per_frame() {
        let mut r = TrRenderer::new(Box::new(NoWindow));
        let mut n = 0;
        while r.r_get_command_buffer(RenderCommand::DrawSurfs {
            refdef: Box::default(),
            view_parms: Box::default(),
            first_draw_surf: 0,
            num_draw_surfs: 0,
        }) {
            n += 1;
        }
        assert_eq!(n, (MAX_RENDER_COMMANDS - 8) / cmd_size::DRAW_SURFS);
    }
}
