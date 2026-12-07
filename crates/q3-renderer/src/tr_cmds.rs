//! The front end side of the render command queue and frame begin/end.
//! Port of `tr_cmds.c`. Group C. No SMP: issuing the commands runs the
//! back end on this thread.

use q3_client::refapi::StereoFrame;
use q3_common::common::Common;
use q3_common::error::Q3Result;

use crate::{RenderCommand, TrRenderer};

impl TrRenderer {
    /// `R_InitCommandBuffers`: allocates `back_end_data` (`max_polys`,
    /// `max_polyverts`).
    pub fn r_init_command_buffers(&mut self) {
        todo!("R_InitCommandBuffers")
    }

    /// `R_ShutdownCommandBuffers`.
    pub fn r_shutdown_command_buffers(&mut self) {
        todo!("R_ShutdownCommandBuffers")
    }

    /// `R_IssueRenderCommands`: runs the queued commands through the back
    /// end (`rb_execute_render_commands`) and clears the queue.
    pub fn r_issue_render_commands(
        &mut self,
        com: &mut Common,
        run_performance_counters: bool,
    ) -> Q3Result<()> {
        let _ = (com, run_performance_counters);
        todo!("R_IssueRenderCommands")
    }

    /// `R_SyncRenderThread`: flushes the queue (if registered) before the
    /// front end touches GL state (texture uploads etc.).
    pub fn r_sync_render_thread(&mut self, com: &mut Common) -> Q3Result<()> {
        let _ = com;
        todo!("R_SyncRenderThread")
    }

    /// `R_GetCommandBuffer`: queues `cmd`; false if the frame's command
    /// budget (`MAX_RENDER_COMMANDS` C bytes) is used up.
    pub fn r_get_command_buffer(&mut self, cmd: RenderCommand) -> bool {
        let _ = cmd;
        todo!("R_GetCommandBuffer")
    }

    /// `R_AddDrawSurfCmd`: queues drawing of
    /// `back_end_data.draw_surfs[first_draw_surf..][..num_draw_surfs]` with
    /// the current `tr.refdef` / `tr.view_parms`.
    pub fn r_add_draw_surf_cmd(&mut self, first_draw_surf: usize, num_draw_surfs: usize) {
        let _ = (first_draw_surf, num_draw_surfs);
        todo!("R_AddDrawSurfCmd")
    }

    /// `RE_SetColor`: `None` = white.
    pub fn re_set_color(&mut self, rgba: Option<[f32; 4]>) {
        let _ = rgba;
        todo!("RE_SetColor")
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
        let _ = (x, y, w, h, s1, t1, s2, t2, h_shader);
        todo!("RE_StretchPic")
    }

    /// `RE_BeginFrame`: applies changed cvars (texture mode, gamma,
    /// overdraw, draw buffer), checks GL errors (ERR_FATAL) and queues the
    /// draw buffer command.
    pub fn re_begin_frame(&mut self, com: &mut Common, stereo: StereoFrame) -> Q3Result<()> {
        let _ = (com, stereo);
        todo!("RE_BeginFrame")
    }

    /// `RE_EndFrame`: queues the swap, issues the frame's commands and
    /// returns `(frontEndMsec, backEndMsec)`.
    pub fn re_end_frame(&mut self, com: &mut Common) -> Q3Result<(i32, i32)> {
        let _ = com;
        todo!("RE_EndFrame")
    }
}
