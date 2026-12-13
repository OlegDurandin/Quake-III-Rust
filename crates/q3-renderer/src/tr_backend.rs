//! The back end: GL state caching, executing the render command list,
//! drawing sorted surfaces and 2D pics, raw (cinematic) images. Port of
//! `tr_backend.c`. Group D. `RB_RenderThread` is gone (no SMP).

use q3_client::refapi::{RDF_HYPERSPACE, RDF_NOWORLDMODEL, RF_DEPTHHACK};
use q3_common::common::Common;
use q3_common::drop_error;
use q3_common::error::Q3Result;
use q3_shared::com_printf;
use q3_shared::{ENTITYNUM_WORLD, math::Vec3};

use crate::qgl::{self, GLenum};
use crate::tr_light::r_transform_dlights;
use crate::tr_main::r_rotate_for_entity;
use crate::{
    CullType, EntityRef, GLS_ATEST_BITS, GLS_ATEST_GE_80, GLS_ATEST_GT_0, GLS_ATEST_LT_80,
    GLS_DEFAULT, GLS_DEPTHFUNC_EQUAL, GLS_DEPTHMASK_TRUE, GLS_DEPTHTEST_DISABLE, GLS_DSTBLEND_BITS,
    GLS_DSTBLEND_DST_ALPHA, GLS_DSTBLEND_ONE, GLS_DSTBLEND_ONE_MINUS_DST_ALPHA,
    GLS_DSTBLEND_ONE_MINUS_SRC_ALPHA, GLS_DSTBLEND_ONE_MINUS_SRC_COLOR, GLS_DSTBLEND_SRC_ALPHA,
    GLS_DSTBLEND_SRC_COLOR, GLS_DSTBLEND_ZERO, GLS_POLYMODE_LINE, GLS_SRCBLEND_ALPHA_SATURATE,
    GLS_SRCBLEND_BITS, GLS_SRCBLEND_DST_ALPHA, GLS_SRCBLEND_DST_COLOR, GLS_SRCBLEND_ONE,
    GLS_SRCBLEND_ONE_MINUS_DST_ALPHA, GLS_SRCBLEND_ONE_MINUS_DST_COLOR,
    GLS_SRCBLEND_ONE_MINUS_SRC_ALPHA, GLS_SRCBLEND_SRC_ALPHA, GLS_SRCBLEND_ZERO, ImageIndex,
    RenderCommand, ShaderIndex, TrRenderer,
};

/// `s_flipMatrix`: converts from our coordinate system (looking down X)
/// to OpenGL's coordinate system (looking down -Z).
pub const S_FLIP_MATRIX: [f32; 16] = [
    0.0, 0.0, -1.0, 0.0, //
    -1.0, 0.0, 0.0, 0.0, //
    0.0, 1.0, 0.0, 0.0, //
    0.0, 0.0, 0.0, 1.0,
];

/// The `glBlendFunc` source factor of the `GLS_SRCBLEND_*` bits of
/// `state_bits` (`None` if invalid).
pub fn src_blend_factor(state_bits: u32) -> Option<GLenum> {
    Some(match state_bits & GLS_SRCBLEND_BITS {
        GLS_SRCBLEND_ZERO => qgl::GL_ZERO,
        GLS_SRCBLEND_ONE => qgl::GL_ONE,
        GLS_SRCBLEND_DST_COLOR => qgl::GL_DST_COLOR,
        GLS_SRCBLEND_ONE_MINUS_DST_COLOR => qgl::GL_ONE_MINUS_DST_COLOR,
        GLS_SRCBLEND_SRC_ALPHA => qgl::GL_SRC_ALPHA,
        GLS_SRCBLEND_ONE_MINUS_SRC_ALPHA => qgl::GL_ONE_MINUS_SRC_ALPHA,
        GLS_SRCBLEND_DST_ALPHA => qgl::GL_DST_ALPHA,
        GLS_SRCBLEND_ONE_MINUS_DST_ALPHA => qgl::GL_ONE_MINUS_DST_ALPHA,
        GLS_SRCBLEND_ALPHA_SATURATE => qgl::GL_SRC_ALPHA_SATURATE,
        _ => return None,
    })
}

/// The `glBlendFunc` destination factor of the `GLS_DSTBLEND_*` bits of
/// `state_bits` (`None` if invalid).
pub fn dst_blend_factor(state_bits: u32) -> Option<GLenum> {
    Some(match state_bits & GLS_DSTBLEND_BITS {
        GLS_DSTBLEND_ZERO => qgl::GL_ZERO,
        GLS_DSTBLEND_ONE => qgl::GL_ONE,
        GLS_DSTBLEND_SRC_COLOR => qgl::GL_SRC_COLOR,
        GLS_DSTBLEND_ONE_MINUS_SRC_COLOR => qgl::GL_ONE_MINUS_SRC_COLOR,
        GLS_DSTBLEND_SRC_ALPHA => qgl::GL_SRC_ALPHA,
        GLS_DSTBLEND_ONE_MINUS_SRC_ALPHA => qgl::GL_ONE_MINUS_SRC_ALPHA,
        GLS_DSTBLEND_DST_ALPHA => qgl::GL_DST_ALPHA,
        GLS_DSTBLEND_ONE_MINUS_DST_ALPHA => qgl::GL_ONE_MINUS_DST_ALPHA,
        _ => return None,
    })
}

/// The clip plane `RB_BeginDrawingView` loads for a portal view (in the
/// flipped eye space of `s_flipMatrix`).
pub fn portal_clip_plane(view: &crate::ViewParms) -> [f64; 4] {
    let n = view.portal_plane.normal;
    let plane = [n[0], n[1], n[2], view.portal_plane.dist];
    let pv = Vec3::new(plane[0], plane[1], plane[2]);
    let axis = &view.ori.axis;
    [
        axis[0].dot(pv) as f64,
        axis[1].dot(pv) as f64,
        axis[2].dot(pv) as f64,
        (pv.dot(view.ori.origin) - plane[3]) as f64,
    ]
}

/// The `RB_StretchPic` quad: `(xyz, st)` of its four vertexes.
#[allow(clippy::too_many_arguments)]
pub fn stretch_pic_quad(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    s1: f32,
    t1: f32,
    s2: f32,
    t2: f32,
) -> [([f32; 3], [f32; 2]); 4] {
    [
        ([x, y, 0.0], [s1, t1]),
        ([x + w, y, 0.0], [s2, t1]),
        ([x + w, y + h, 0.0], [s2, t2]),
        ([x, y + h, 0.0], [s1, t2]),
    ]
}

impl TrRenderer {
    /// `GL_Bind`: binds `image` on the current TMU (`r_nobind` binds the
    /// dlight image).
    pub fn gl_bind(&mut self, image: ImageIndex) {
        let image = if image < self.tr.images.len() {
            image
        } else {
            // ioq3-style safety: an invalid image binds the default image
            com_printf!("WARNING: GL_Bind: NULL image\n");
            self.tr.default_image
        };
        let Some(img) = self.tr.images.get(image) else {
            return;
        };
        let mut texnum = img.texnum;

        if self.cvars.r_nobind.integer() != 0 {
            // performance evaluation option
            if let Some(d) = self.tr.images.get(self.tr.dlight_image) {
                texnum = d.texnum;
            }
        }

        let tmu = self.gl_state.currenttmu as usize & 1;
        if self.gl_state.currenttextures[tmu] != texnum {
            self.tr.images[image].frame_used = self.tr.frame_count;
            self.gl_state.currenttextures[tmu] = texnum;
            let gl = self.gl();
            // SAFETY: the context is current while the renderer runs.
            unsafe { gl.bind_texture(qgl::GL_TEXTURE_2D, texnum) };
        }
    }

    /// `GL_SelectTexture`: unit 0 or 1; ERR_DROP otherwise.
    pub fn gl_select_texture(&mut self, unit: i32) -> Q3Result<()> {
        if self.gl_state.currenttmu == unit {
            return Ok(());
        }

        let tex = match unit {
            0 => qgl::GL_TEXTURE0_ARB,
            1 => qgl::GL_TEXTURE1_ARB,
            _ => drop_error!("GL_SelectTexture: unit = {unit}"),
        };
        let gl = self.gl();
        // SAFETY: current context.
        unsafe {
            gl.active_texture_arb(tex);
            gl.client_active_texture_arb(tex);
        }

        self.gl_state.currenttmu = unit;
        Ok(())
    }

    /// `GL_Cull`.
    pub fn gl_cull(&mut self, cull_type: CullType) {
        if self.gl_state.face_culling == cull_type && !self.shade.cull_invalid {
            return;
        }

        self.gl_state.face_culling = cull_type;
        self.shade.cull_invalid = false;
        let gl = self.gl();

        // SAFETY: current context.
        unsafe {
            if cull_type == CullType::TwoSided {
                gl.disable(qgl::GL_CULL_FACE);
            } else {
                gl.enable(qgl::GL_CULL_FACE);

                let mut cull_front = cull_type == CullType::FrontSided;
                if self.back_end.view_parms.is_mirror {
                    cull_front = !cull_front;
                }
                gl.cull_face(if cull_front { qgl::GL_FRONT } else { qgl::GL_BACK });
            }
        }
    }

    /// `GL_TexEnv`: `GL_MODULATE`, `GL_REPLACE`, `GL_DECAL` or `GL_ADD`;
    /// ERR_DROP otherwise.
    pub fn gl_tex_env(&mut self, env: u32) -> Q3Result<()> {
        let tmu = self.gl_state.currenttmu as usize & 1;
        if env == self.gl_state.tex_env[tmu] {
            return Ok(());
        }

        self.gl_state.tex_env[tmu] = env;

        match env {
            qgl::GL_MODULATE | qgl::GL_REPLACE | qgl::GL_DECAL | qgl::GL_ADD => {
                let gl = self.gl();
                // SAFETY: current context.
                unsafe { gl.tex_envf(qgl::GL_TEXTURE_ENV, qgl::GL_TEXTURE_ENV_MODE, env as f32) };
                Ok(())
            }
            _ => drop_error!("GL_TexEnv: invalid env '{env}' passed"),
        }
    }

    /// `GL_State`: applies the changed `GLS_*` bits; ERR_DROP for invalid
    /// blend bits.
    pub fn gl_state(&mut self, state_bits: u32) -> Q3Result<()> {
        let diff = state_bits ^ self.gl_state.gl_state_bits;

        if diff == 0 {
            return Ok(());
        }
        let gl = self.gl();

        // SAFETY (all blocks): current context.

        //
        // check depthFunc bits
        //
        if diff & GLS_DEPTHFUNC_EQUAL != 0 {
            let f = if state_bits & GLS_DEPTHFUNC_EQUAL != 0 { qgl::GL_EQUAL } else { qgl::GL_LEQUAL };
            unsafe { gl.depth_func(f) };
        }

        //
        // check blend bits
        //
        if diff & (GLS_SRCBLEND_BITS | GLS_DSTBLEND_BITS) != 0 {
            if state_bits & (GLS_SRCBLEND_BITS | GLS_DSTBLEND_BITS) != 0 {
                let Some(src_factor) = src_blend_factor(state_bits) else {
                    drop_error!("GL_State: invalid src blend state bits");
                };
                let Some(dst_factor) = dst_blend_factor(state_bits) else {
                    drop_error!("GL_State: invalid dst blend state bits");
                };
                unsafe {
                    gl.enable(qgl::GL_BLEND);
                    gl.blend_func(src_factor, dst_factor);
                }
            } else {
                unsafe { gl.disable(qgl::GL_BLEND) };
            }
        }

        //
        // check depthmask
        //
        if diff & GLS_DEPTHMASK_TRUE != 0 {
            let m = if state_bits & GLS_DEPTHMASK_TRUE != 0 { qgl::GL_TRUE } else { qgl::GL_FALSE };
            unsafe { gl.depth_mask(m) };
        }

        //
        // fill/line mode
        //
        if diff & GLS_POLYMODE_LINE != 0 {
            let m = if state_bits & GLS_POLYMODE_LINE != 0 { qgl::GL_LINE } else { qgl::GL_FILL };
            unsafe { gl.polygon_mode(qgl::GL_FRONT_AND_BACK, m) };
        }

        //
        // depthtest
        //
        if diff & GLS_DEPTHTEST_DISABLE != 0 {
            if state_bits & GLS_DEPTHTEST_DISABLE != 0 {
                unsafe { gl.disable(qgl::GL_DEPTH_TEST) };
            } else {
                unsafe { gl.enable(qgl::GL_DEPTH_TEST) };
            }
        }

        //
        // alpha test
        //
        if diff & GLS_ATEST_BITS != 0 {
            unsafe {
                match state_bits & GLS_ATEST_BITS {
                    0 => gl.disable(qgl::GL_ALPHA_TEST),
                    GLS_ATEST_GT_0 => {
                        gl.enable(qgl::GL_ALPHA_TEST);
                        gl.alpha_func(qgl::GL_GREATER, 0.0);
                    }
                    GLS_ATEST_LT_80 => {
                        gl.enable(qgl::GL_ALPHA_TEST);
                        gl.alpha_func(qgl::GL_LESS, 0.5);
                    }
                    GLS_ATEST_GE_80 => {
                        gl.enable(qgl::GL_ALPHA_TEST);
                        gl.alpha_func(qgl::GL_GEQUAL, 0.5);
                    }
                    _ => {} // assert( 0 )
                }
            }
        }

        self.gl_state.gl_state_bits = state_bits;
        Ok(())
    }

    /// `RB_Hyperspace`: a player has predicted a teleport, but hasn't
    /// arrived yet.
    fn rb_hyperspace(&mut self) {
        let c = (self.back_end.refdef.time & 255) as f32 / 255.0f32;
        let gl = self.gl();
        // SAFETY: current context.
        unsafe {
            gl.clear_color(c, c, c, 1.0);
            gl.clear(qgl::GL_COLOR_BUFFER_BIT);
        }

        self.back_end.is_hyperspace = true;
    }

    /// `SetViewportAndScissor`.
    fn set_viewport_and_scissor(&self) {
        let gl = self.gl();
        let vp = &self.back_end.view_parms;
        // SAFETY: current context; the matrix is a local copy.
        unsafe {
            gl.matrix_mode(qgl::GL_PROJECTION);
            gl.load_matrixf(vp.projection_matrix.as_ptr());
            gl.matrix_mode(qgl::GL_MODELVIEW);

            // set the window clipping
            gl.viewport(vp.viewport_x, vp.viewport_y, vp.viewport_width, vp.viewport_height);
            gl.scissor(vp.viewport_x, vp.viewport_y, vp.viewport_width, vp.viewport_height);
        }
    }

    /// `RB_BeginDrawingView`: any mirrored or portaled views have already
    /// been drawn, so prepare to actually render the visible surfaces for
    /// this view.
    pub fn rb_begin_drawing_view(&mut self) -> Q3Result<()> {
        let gl = self.gl();

        // sync with gl if needed
        let r_finish = self.cvars.r_finish.integer();
        if r_finish == 1 && !self.gl_state.finish_called {
            // SAFETY: current context.
            unsafe { gl.finish() };
            self.gl_state.finish_called = true;
        }
        if r_finish == 0 {
            self.gl_state.finish_called = true;
        }

        // we will need to change the projection matrix before drawing
        // 2D images again
        self.back_end.projection_2d = false;

        //
        // set the modelview matrix for the viewer
        //
        self.set_viewport_and_scissor();

        // ensures that depth writes are enabled for the depth clear
        self.gl_state(GLS_DEFAULT)?;
        // clear relevant buffers
        let mut clear_bits = qgl::GL_DEPTH_BUFFER_BIT;

        if self.cvars.r_measure_overdraw.integer() != 0 || self.cvars.r_shadows.integer() == 2 {
            clear_bits |= qgl::GL_STENCIL_BUFFER_BIT;
        }
        if self.cvars.r_fastsky.integer() != 0 && self.back_end.refdef.rdflags & RDF_NOWORLDMODEL == 0 {
            clear_bits |= qgl::GL_COLOR_BUFFER_BIT; // FIXME: only if sky shaders have been used
            // SAFETY: current context.
            unsafe { gl.clear_color(0.0, 0.0, 0.0, 1.0) }; // FIXME: get color of sky
        }
        // SAFETY: current context.
        unsafe { gl.clear(clear_bits) };

        if self.back_end.refdef.rdflags & RDF_HYPERSPACE != 0 {
            self.rb_hyperspace();
            return Ok(());
        } else {
            self.back_end.is_hyperspace = false;
        }

        self.shade.cull_invalid = true; // force face culling to set next time

        // we will only draw a sun if there was sky rendered in this view
        self.back_end.sky_rendered_this_view = false;

        // clip to the plane of the portal
        // SAFETY: current context; the plane and matrix are locals.
        unsafe {
            if self.back_end.view_parms.is_portal {
                let plane2 = portal_clip_plane(&self.back_end.view_parms);
                gl.load_matrixf(S_FLIP_MATRIX.as_ptr());
                gl.clip_plane(qgl::GL_CLIP_PLANE0, plane2.as_ptr());
                gl.enable(qgl::GL_CLIP_PLANE0);
            } else {
                gl.disable(qgl::GL_CLIP_PLANE0);
            }
        }
        Ok(())
    }

    /// `RB_RenderDrawSurfList`: draws
    /// `back_end_data.draw_surfs[first..][..num]`.
    ///
    /// ioq3: the original time is kept as a double (`refdef.float_time`).
    pub fn rb_render_draw_surf_list(&mut self, first: usize, num: usize) -> Q3Result<()> {
        let gl = self.gl();

        // save original time for entity shader offsets
        let original_time = self.back_end.refdef.float_time;

        // clear the z buffer, set the modelview, etc
        self.rb_begin_drawing_view()?;

        // draw everything
        let mut old_entity_num = -1;
        self.back_end.current_entity = EntityRef::World;
        let mut old_shader: Option<ShaderIndex> = None;
        let mut old_fog_num = -1;
        let mut old_depth_range = false;
        let mut old_dlighted = 0;
        let mut old_sort: Option<u32> = None;
        let mut depth_range = false;

        self.back_end.pc.c_surfaces += num as i32;

        let end = (first + num).min(self.back_end_data.draw_surfs.len());
        let mut result = Ok(());
        for i in first.min(end)..end {
            let draw_surf = self.back_end_data.draw_surfs[i];
            if Some(draw_surf.sort) == old_sort {
                // fast path, same as previous sort
                if let Err(e) = self.rb_surface(draw_surf.surface) {
                    result = Err(e);
                    break;
                }
                continue;
            }
            old_sort = Some(draw_surf.sort);
            let (entity_num, shader, fog_num, dlighted) = self.r_decompose_sort(draw_surf.sort);

            //
            // change the tess parameters if needed
            // a "entityMergable" shader is a shader that can have surfaces from seperate
            // entities merged into a single batch, like smoke and blood puff sprites
            if Some(shader) != old_shader
                || fog_num != old_fog_num
                || dlighted != old_dlighted
                || (entity_num != old_entity_num && !self.tr.shaders[shader].entity_mergable)
            {
                if old_shader.is_some()
                    && let Err(e) = self.rb_end_surface()
                {
                    result = Err(e);
                    break;
                }
                self.rb_begin_surface(shader, fog_num);
                old_shader = Some(shader);
                old_fog_num = fog_num;
                old_dlighted = dlighted;
            }

            //
            // change the modelview matrix if needed
            //
            if entity_num != old_entity_num {
                depth_range = false;
                let time_offset = self.tr.shaders[self.tess.shader].time_offset as f64;

                if entity_num != ENTITYNUM_WORLD {
                    let ent_ref = EntityRef::Scene(self.back_end.refdef.first_entity + entity_num as usize);
                    self.back_end.current_entity = ent_ref;
                    let ent = *self.entity(ent_ref);
                    self.back_end.refdef.float_time = original_time - ent.e.shader_time as f64;
                    // we have to reset the shaderTime as well otherwise image animations start
                    // from the wrong frame
                    self.tess.shader_time = self.back_end.refdef.float_time - time_offset;

                    // set up the transformation matrix
                    self.back_end.ori = r_rotate_for_entity(&ent, &self.back_end.view_parms);

                    // set up the dynamic lighting if needed
                    if ent.need_dlights {
                        self.transform_back_end_dlights();
                    }

                    if ent.e.renderfx & RF_DEPTHHACK != 0 {
                        // hack the depth range to prevent view model from poking into walls
                        depth_range = true;
                    }
                } else {
                    self.back_end.current_entity = EntityRef::World;
                    self.back_end.refdef.float_time = original_time;
                    self.back_end.ori = self.back_end.view_parms.world;
                    // we have to reset the shaderTime as well otherwise image animations on
                    // the world (like water) continue with the wrong frame
                    self.tess.shader_time = self.back_end.refdef.float_time - time_offset;
                    self.transform_back_end_dlights();
                }

                // SAFETY: current context; the matrix is in `back_end`.
                unsafe { gl.load_matrixf(self.back_end.ori.model_matrix.as_ptr()) };

                //
                // change depthrange if needed
                //
                if old_depth_range != depth_range {
                    // SAFETY: current context.
                    unsafe {
                        if depth_range {
                            gl.depth_range(0.0, 0.3);
                        } else {
                            gl.depth_range(0.0, 1.0);
                        }
                    }
                    old_depth_range = depth_range;
                }

                old_entity_num = entity_num;
            }

            // add the triangles for this surface
            if let Err(e) = self.rb_surface(draw_surf.surface) {
                result = Err(e);
                break;
            }
        }

        self.back_end.refdef.float_time = original_time;
        result?;

        // draw the contents of the last shader batch
        if old_shader.is_some() {
            self.rb_end_surface()?;
        }

        // go back to the world modelview matrix
        // SAFETY: current context.
        unsafe {
            gl.load_matrixf(self.back_end.view_parms.world.model_matrix.as_ptr());
            if depth_range {
                gl.depth_range(0.0, 1.0);
            }
        }

        // (RB_DrawSun is `#if 0` in 1.32)

        // darken down any stencil shadows
        self.rb_shadow_finish()?;

        // add light flares on lights that aren't obscured
        self.rb_render_flares()
    }

    /// `R_TransformDlights( backEnd.refdef.num_dlights,
    /// backEnd.refdef.dlights, &backEnd.or )`.
    fn transform_back_end_dlights(&mut self) {
        let first = self.back_end.refdef.first_dlight;
        let len = self.back_end_data.dlights.len();
        let start = first.min(len);
        let end = (first + self.back_end.refdef.num_dlights).min(len);
        r_transform_dlights(&mut self.back_end_data.dlights[start..end], &self.back_end.ori);
    }

    /// `RB_SetGL2D`.
    ///
    /// ioq3 fixes: face culling goes through `GL_Cull` (C disables it
    /// behind the state cache) and the time is a double.
    pub fn rb_set_gl_2d(&mut self) -> Q3Result<()> {
        self.back_end.projection_2d = true;
        let gl = self.gl();
        let (w, h) = (self.gl_config.vid_width, self.gl_config.vid_height);

        // set 2D virtual screen size
        // SAFETY: current context.
        unsafe {
            gl.viewport(0, 0, w, h);
            gl.scissor(0, 0, w, h);
            gl.matrix_mode(qgl::GL_PROJECTION);
            gl.load_identity();
            gl.ortho(0.0, w as f64, h as f64, 0.0, 0.0, 1.0);
            gl.matrix_mode(qgl::GL_MODELVIEW);
            gl.load_identity();
        }

        self.gl_state(GLS_DEPTHTEST_DISABLE | GLS_SRCBLEND_SRC_ALPHA | GLS_DSTBLEND_ONE_MINUS_SRC_ALPHA)?;

        self.gl_cull(CullType::TwoSided);
        // SAFETY: current context.
        unsafe { gl.disable(qgl::GL_CLIP_PLANE0) };

        // set time for 2D shaders
        self.back_end.refdef.time = self.milliseconds();
        self.back_end.refdef.float_time = self.back_end.refdef.time as f64 * 0.001;
        Ok(())
    }

    /// `RE_StretchRaw`: draws a raw RGBA frame (cinematics) into a screen
    /// rectangle through scratch image `client`. ERR_DROP if `cols`/`rows`
    /// aren't powers of two.
    ///
    /// ioq3 fixes: a pending 2D batch is drawn first, and the upload goes
    /// through `RE_UploadCinematic`. Also checks `client` and the size of
    /// `data` (C trusts both).
    #[allow(clippy::too_many_arguments)]
    pub fn re_stretch_raw(
        &mut self,
        com: &mut Common,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        cols: i32,
        rows: i32,
        data: &[u8],
        client: i32,
        dirty: bool,
    ) -> Q3Result<()> {
        if !self.tr.registered {
            return Ok(());
        }
        self.r_sync_render_thread(com)?;

        if self.tess.num_indexes != 0 {
            self.rb_end_surface()?;
        }

        // our extension: a backend gets the frame, then draws the quad
        if self.has_backend {
            if cols <= 0 || rows <= 0 || cols & (cols - 1) != 0 || rows & (rows - 1) != 0 {
                drop_error!("Draw_StretchRaw: size not a power of 2: {cols} by {rows}");
            }
            self.re_upload_cinematic(w, h, cols, rows, data, client, dirty);
            let image = usize::try_from(client).ok().and_then(|c| self.tr.scratch_image.get(c)).copied();
            if let Some(image) = image.filter(|&i| i < self.tr.images.len()) {
                self.with_backend_mut(|b, tr| b.stretch_raw(tr, x, y, w, h, cols, rows, image));
            }
            return Ok(());
        }

        let gl = self.gl();
        // we definately want to sync every frame for the cinematics
        // SAFETY: current context.
        unsafe { gl.finish() };

        let start = if self.cvars.r_speeds.integer() != 0 { self.milliseconds() } else { 0 };

        // make sure rows and cols are powers of 2
        if cols <= 0 || rows <= 0 || cols & (cols - 1) != 0 || rows & (rows - 1) != 0 {
            drop_error!("Draw_StretchRaw: size not a power of 2: {cols} by {rows}");
        }

        self.re_upload_cinematic(w, h, cols, rows, data, client, dirty);

        if self.cvars.r_speeds.integer() != 0 {
            let end = self.milliseconds();
            com_printf!("qglTexSubImage2D {}, {}: {} msec\n", cols, rows, end - start);
        }

        self.rb_set_gl_2d()?;

        let il = self.tr.identity_light;
        let (cf, rf) = (cols as f32, rows as f32);
        let (x, y, w, h) = (x as f32, y as f32, w as f32, h as f32);
        // SAFETY: current context.
        unsafe {
            gl.color3f(il, il, il);

            gl.begin(qgl::GL_QUADS);
            gl.tex_coord2f(0.5f32 / cf, 0.5f32 / rf);
            gl.vertex2f(x, y);
            gl.tex_coord2f((cf - 0.5f32) / cf, 0.5f32 / rf);
            gl.vertex2f(x + w, y);
            gl.tex_coord2f((cf - 0.5f32) / cf, (rf - 0.5f32) / rf);
            gl.vertex2f(x + w, y + h);
            gl.tex_coord2f(0.5f32 / cf, (rf - 0.5f32) / rf);
            gl.vertex2f(x, y + h);
            gl.end();
        }
        Ok(())
    }

    /// `RE_UploadCinematic`: uploads a raw frame into scratch image
    /// `client` (for `videoMap` shaders).
    ///
    /// Safety checks (not in C): an out of range `client` or a `data`
    /// shorter than `cols * rows * 4` bytes is ignored with a warning.
    #[allow(clippy::too_many_arguments)]
    pub fn re_upload_cinematic(
        &mut self,
        w: i32,
        h: i32,
        cols: i32,
        rows: i32,
        data: &[u8],
        client: i32,
        dirty: bool,
    ) {
        let _ = (w, h);
        let Some(&image) = usize::try_from(client).ok().and_then(|c| self.tr.scratch_image.get(c))
        else {
            com_printf!("WARNING: RE_UploadCinematic: bad client {}\n", client);
            return;
        };
        if cols <= 0 || rows <= 0 || data.len() < cols as usize * rows as usize * 4 {
            com_printf!("WARNING: RE_UploadCinematic: bad frame {}x{}\n", cols, rows);
            return;
        }
        if image >= self.tr.images.len() {
            return;
        }

        // our extension: a backend gets the frame when GL would upload it
        if self.has_backend {
            let img = &mut self.tr.images[image];
            let resized = cols != img.width || rows != img.height;
            if resized {
                img.width = cols;
                img.upload_width = cols;
                img.height = rows;
                img.upload_height = rows;
            }
            if resized || dirty {
                let len = cols as usize * rows as usize * 4;
                self.with_backend_mut(|b, _| b.update_image(image, cols, rows, &data[..len]));
            }
            return;
        }

        self.gl_bind(image);
        let gl = self.gl();

        // if the scratchImage isn't in the format we want, specify it as a new texture
        let img = &mut self.tr.images[image];
        // SAFETY: current context; `data` holds cols * rows RGBA pixels.
        unsafe {
            if cols != img.width || rows != img.height {
                img.width = cols;
                img.upload_width = cols;
                img.height = rows;
                img.upload_height = rows;
                gl.tex_image_2d(
                    qgl::GL_TEXTURE_2D,
                    0,
                    qgl::GL_RGB8 as i32,
                    cols,
                    rows,
                    0,
                    qgl::GL_RGBA,
                    qgl::GL_UNSIGNED_BYTE,
                    data.as_ptr().cast(),
                );
                gl.tex_parameterf(qgl::GL_TEXTURE_2D, qgl::GL_TEXTURE_MIN_FILTER, qgl::GL_LINEAR as f32);
                gl.tex_parameterf(qgl::GL_TEXTURE_2D, qgl::GL_TEXTURE_MAG_FILTER, qgl::GL_LINEAR as f32);
                gl.tex_parameterf(qgl::GL_TEXTURE_2D, qgl::GL_TEXTURE_WRAP_S, qgl::GL_CLAMP as f32);
                gl.tex_parameterf(qgl::GL_TEXTURE_2D, qgl::GL_TEXTURE_WRAP_T, qgl::GL_CLAMP as f32);
            } else if dirty {
                // otherwise, just subimage upload it so that drivers can tell we are going to be changing
                // it and don't try and do a texture compression
                gl.tex_sub_image_2d(
                    qgl::GL_TEXTURE_2D,
                    0,
                    0,
                    0,
                    cols,
                    rows,
                    qgl::GL_RGBA,
                    qgl::GL_UNSIGNED_BYTE,
                    data.as_ptr().cast(),
                );
            }
        }
    }

    /// `RB_SetColor`.
    fn rb_set_color(&mut self, color: [f32; 4]) {
        for (d, c) in self.back_end.color_2d.iter_mut().zip(color) {
            *d = (c * 255.0) as u8;
        }
    }

    /// `RB_StretchPic`.
    #[allow(clippy::too_many_arguments)]
    fn rb_stretch_pic(
        &mut self,
        shader: ShaderIndex,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        s1: f32,
        t1: f32,
        s2: f32,
        t2: f32,
    ) -> Q3Result<()> {
        if !self.back_end.projection_2d {
            self.rb_set_gl_2d()?;
        }

        if shader != self.tess.shader || !self.shade.has_shader {
            if self.tess.num_indexes != 0 {
                self.rb_end_surface()?;
            }
            self.back_end.current_entity = EntityRef::TwoD;
            self.rb_begin_surface(shader, 0);
        }

        self.rb_checkoverflow(4, 6)?;
        let num_verts = self.tess.num_vertexes;
        let num_indexes = self.tess.num_indexes;

        self.tess.num_vertexes += 4;
        self.tess.num_indexes += 6;

        let nv = num_verts as u32;
        self.tess.indexes[num_indexes..num_indexes + 6]
            .copy_from_slice(&[nv + 3, nv, nv + 2, nv + 2, nv, nv + 1]);

        let color = self.back_end.color_2d;
        for (k, (xyz, st)) in stretch_pic_quad(x, y, w, h, s1, t1, s2, t2).into_iter().enumerate() {
            self.tess.vertex_colors[num_verts + k] = color;
            let p = &mut self.tess.xyz[num_verts + k];
            p[0] = xyz[0];
            p[1] = xyz[1];
            p[2] = xyz[2];
            self.tess.tex_coords[num_verts + k][0] = st;
        }
        Ok(())
    }

    /// `RB_DrawSurfs`.
    fn rb_draw_surfs(
        &mut self,
        refdef: &crate::TrRefdef,
        view_parms: &crate::ViewParms,
        first: usize,
        num: usize,
    ) -> Q3Result<()> {
        // finish any 2D drawing if needed
        if self.tess.num_indexes != 0 {
            self.rb_end_surface()?;
        }

        self.back_end.refdef = *refdef;
        self.back_end.view_parms = *view_parms;

        self.rb_render_draw_surf_list(first, num)?;
        let post = self.cvars.r_bloom.integer() != 0 || self.cvars.r_ssao.integer() != 0;
        if post && refdef.rdflags & (RDF_NOWORLDMODEL | RDF_HYPERSPACE) == 0 {
            let v = view_parms;
            self.pending_post =
                Some(([v.viewport_x, v.viewport_y, v.viewport_width, v.viewport_height], v.projection_matrix));
        }
        Ok(())
    }

    /// `r_ssao`, `r_bloom` (not in C): post-processing of the world view
    /// just drawn, before anything else (2D, another view) lands on top of
    /// it. Occlusion first, so the glow is not darkened.
    fn rb_post_view(&mut self) -> Q3Result<()> {
        let Some((viewport, projection)) = self.pending_post.take() else {
            return Ok(());
        };
        if self.tess.num_indexes != 0 {
            self.rb_end_surface()?;
        }
        let ssao = self.cvars.r_ssao.integer();
        if ssao != 0 {
            let radius = self.cvars.r_ssao_radius.value().max(1.0);
            let intensity = self.cvars.r_ssao_intensity.value().max(0.0);
            self.window.ssao(viewport, &projection, radius, intensity, ssao == 2);
        }
        if self.cvars.r_bloom.integer() != 0 {
            // the gamma pass doubles the frame again: compare in its units
            let scale = 1.0 / (1 << self.tr.overbright_bits) as f32;
            let threshold = self.cvars.r_bloom_threshold.value().max(0.0) * scale;
            let intensity = self.cvars.r_bloom_intensity.value().max(0.0);
            self.window.bloom(viewport, threshold, intensity);
        }
        Ok(())
    }

    /// `RB_DrawBuffer`.
    fn rb_draw_buffer(&mut self, buffer: u32) {
        // r_fbo: the platform binds its scene buffer instead
        let own = self.window.set_draw_buffer(buffer);
        let gl = self.gl();
        // SAFETY: current context.
        unsafe {
            if !own {
                gl.draw_buffer(buffer);
            }

            // clear screen for debugging
            if self.cvars.r_clear.integer() != 0 {
                gl.clear_color(1.0, 0.0, 0.5, 1.0);
                gl.clear(qgl::GL_COLOR_BUFFER_BIT | qgl::GL_DEPTH_BUFFER_BIT);
            }
        }
    }

    /// `RB_ShowImages`: draws every image (`r_showImages`) and finishes.
    /// Used to test for texture thrashing; also called by
    /// `RE_EndRegistration`.
    pub fn rb_show_images(&mut self) -> Q3Result<()> {
        if !self.back_end.projection_2d {
            self.rb_set_gl_2d()?;
        }
        let gl = self.gl();

        // SAFETY: current context.
        unsafe {
            gl.clear(qgl::GL_COLOR_BUFFER_BIT);
            gl.finish();
        }

        let start = self.milliseconds();

        let show = self.cvars.r_show_images.integer();
        for i in 0..self.tr.images.len() {
            let image = &self.tr.images[i];
            // (integer divisions, as in C)
            let mut w = (self.gl_config.vid_width / 20) as f32;
            let mut h = (self.gl_config.vid_height / 15) as f32;
            let x = (i % 20) as f32 * w;
            let y = (i / 20) as f32 * h;

            // show in proportional size in mode 2
            if show == 2 {
                w *= image.upload_width as f32 / 512.0f32;
                h *= image.upload_height as f32 / 512.0f32;
            }

            self.gl_bind(i);
            // SAFETY: current context.
            unsafe {
                gl.begin(qgl::GL_QUADS);
                gl.tex_coord2f(0.0, 0.0);
                gl.vertex2f(x, y);
                gl.tex_coord2f(1.0, 0.0);
                gl.vertex2f(x + w, y);
                gl.tex_coord2f(1.0, 1.0);
                gl.vertex2f(x + w, y + h);
                gl.tex_coord2f(0.0, 1.0);
                gl.vertex2f(x, y + h);
                gl.end();
            }
        }

        // SAFETY: current context.
        unsafe { gl.finish() };

        let end = self.milliseconds();
        com_printf!("{} msec to draw all images\n", end - start);
        Ok(())
    }

    /// A screenshot deferred to the end of the frame: the frame is
    /// finished (2D included) and not yet through the gamma pass of
    /// `window.swap_buffers`, so the shot gets the gamma correction once.
    fn rb_pending_screenshot(&mut self, com: &mut Common) -> Q3Result<()> {
        let Some(RenderCommand::Screenshot { x, y, width, height, file_name, jpeg }) = self.pending_screenshot.take()
        else {
            return Ok(());
        };
        if self.tess.num_indexes != 0 {
            self.rb_end_surface()?;
        }
        self.rb_take_screenshot_cmd(com, x, y, width, height, &file_name, jpeg)
    }

    /// `RB_SwapBuffers`: `GLimp_EndFrame` is `window.swap_buffers`.
    fn rb_swap_buffers(&mut self) -> Q3Result<()> {
        // finish any 2D drawing if needed
        if self.tess.num_indexes != 0 {
            self.rb_end_surface()?;
        }

        // texture swapping test
        if self.cvars.r_show_images.integer() != 0 {
            self.rb_show_images()?;
        }

        let gl = self.gl();

        // we measure overdraw by reading back the stencil buffer and
        // counting up the number of increments that have happened
        if self.cvars.r_measure_overdraw.integer() != 0 {
            if !self.presented {
                self.window.prepare_read();
            }
            let (w, h) = (self.gl_config.vid_width.max(0), self.gl_config.vid_height.max(0));
            let mut stencil_readback = vec![0u8; w as usize * h as usize];
            // SAFETY: current context; the buffer holds w * h bytes.
            unsafe {
                gl.pixel_storei(qgl::GL_PACK_ALIGNMENT, 1);
                gl.read_pixels(
                    0,
                    0,
                    w,
                    h,
                    qgl::GL_STENCIL_INDEX,
                    qgl::GL_UNSIGNED_BYTE,
                    stencil_readback.as_mut_ptr().cast(),
                );
            }
            let sum: i64 = stencil_readback.iter().map(|&b| b as i64).sum();
            self.back_end.pc.c_over_draw += sum as f32;
        }

        if !self.gl_state.finish_called {
            // SAFETY: current context.
            unsafe { gl.finish() };
        }

        self.window.swap_buffers();

        self.back_end.projection_2d = false;
        Ok(())
    }

    /// `RB_ExecuteRenderCommands`: runs `back_end_data.commands` (the
    /// screenshot command writes with `com.fs`). The queue is left in
    /// place; `R_IssueRenderCommands` clears it.
    pub fn rb_execute_render_commands(&mut self, com: &mut Common) -> Q3Result<()> {
        let t1 = self.milliseconds();

        let cmds = std::mem::take(&mut self.back_end_data.commands.cmds);
        let mut result = Ok(());
        for cmd in &cmds {
            // before anything else lands on the world view: 2D, or another
            // view (the HUD's 3D models clear the depth); a world view
            // after it is its main view after a portal's, which waits
            if !matches!(cmd, RenderCommand::DrawSurfs { refdef, .. } if refdef.rdflags & (RDF_NOWORLDMODEL | RDF_HYPERSPACE) == 0) {
                result = self.rb_post_view();
                if result.is_err() {
                    break;
                }
            }
            result = match cmd {
                RenderCommand::SetColor { color } => {
                    self.rb_set_color(*color);
                    Ok(())
                }
                &RenderCommand::StretchPic { shader, x, y, w, h, s1, t1, s2, t2 } => {
                    self.rb_stretch_pic(shader, x, y, w, h, s1, t1, s2, t2)
                }
                RenderCommand::DrawSurfs { refdef, view_parms, first_draw_surf, num_draw_surfs } => {
                    self.rb_draw_surfs(refdef, view_parms, *first_draw_surf, *num_draw_surfs)
                }
                RenderCommand::DrawBuffer { buffer } => {
                    self.rb_draw_buffer(*buffer);
                    Ok(())
                }
                RenderCommand::SwapBuffers => {
                    // r_fbo: the final picture is in the back buffer first
                    // (rb_end_surface flushes any 2D still batched)
                    let flushed = if self.tess.num_indexes != 0 { self.rb_end_surface() } else { Ok(()) };
                    self.presented = flushed.is_ok() && self.window.present();
                    let r = flushed.and_then(|_| self.rb_pending_screenshot(com)).and_then(|_| self.rb_swap_buffers());
                    self.presented = false;
                    r
                }
                RenderCommand::Screenshot { .. } if self.window.windowed_gamma() => {
                    // Not in C. With the shader gamma (our macOS window) the
                    // back buffer at this point still holds the previous
                    // frame after its gamma pass, and the shot's gamma
                    // correction would brighten it a second time: take the
                    // shot at the end of this frame, before its gamma pass.
                    self.pending_screenshot = Some(cmd.clone());
                    Ok(())
                }
                RenderCommand::Screenshot { x, y, width, height, file_name, jpeg } => {
                    self.rb_take_screenshot_cmd(com, *x, *y, *width, *height, file_name, *jpeg)
                }
            };
            if result.is_err() {
                break;
            }
        }
        if result.is_ok() {
            result = self.rb_post_view();
        }
        // keep anything queued while running (nothing should be)
        let mut cmds = cmds;
        cmds.append(&mut self.back_end_data.commands.cmds);
        self.back_end_data.commands.cmds = cmds;

        // stop rendering
        let t2 = self.milliseconds();
        self.back_end.pc.msec = t2 - t1;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ViewParms;
    use q3_shared::math::Plane;

    #[test]
    fn blend_factors() {
        assert_eq!(src_blend_factor(GLS_SRCBLEND_SRC_ALPHA), Some(qgl::GL_SRC_ALPHA));
        assert_eq!(src_blend_factor(GLS_SRCBLEND_ALPHA_SATURATE | GLS_DSTBLEND_ONE), Some(qgl::GL_SRC_ALPHA_SATURATE));
        assert_eq!(src_blend_factor(0), None);
        assert_eq!(src_blend_factor(0xa), None);
        assert_eq!(dst_blend_factor(GLS_DSTBLEND_ONE_MINUS_SRC_ALPHA), Some(qgl::GL_ONE_MINUS_SRC_ALPHA));
        assert_eq!(dst_blend_factor(GLS_DSTBLEND_ZERO | GLS_SRCBLEND_ONE), Some(qgl::GL_ZERO));
        assert_eq!(dst_blend_factor(0x90), None);
    }

    #[test]
    fn stretch_pic_vertexes() {
        let q = stretch_pic_quad(10.0, 20.0, 30.0, 40.0, 0.0, 0.25, 1.0, 0.75);
        assert_eq!(q[0], ([10.0, 20.0, 0.0], [0.0, 0.25]));
        assert_eq!(q[2], ([40.0, 60.0, 0.0], [1.0, 0.75]));
        assert_eq!(q[3], ([10.0, 60.0, 0.0], [0.0, 0.75]));
    }

    #[test]
    fn portal_plane_in_eye_space() {
        let mut v = ViewParms::default();
        v.ori.axis = [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.0, 1.0)];
        v.ori.origin = Vec3::new(0.0, 0.0, 10.0);
        v.portal_plane = Plane::new(Vec3::new(0.0, 0.0, 1.0), 4.0);
        assert_eq!(portal_clip_plane(&v), [0.0, 0.0, 1.0, 6.0]);
    }
}
