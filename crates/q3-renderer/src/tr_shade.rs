//! Shading the tessellated surfaces: stage iterators, multitexture,
//! dlight and fog passes. Port of `tr_shade.c`. Group D.
//!
//! `GLimp_LogComment` (`r_logFile`) is not ported: there is no GL call
//! log. The vertex arrays handed to `gl*Pointer` are the arrays of the
//! boxed `tess` (they never move) or the dlight scratch arrays in
//! [`ShadeModState`], which live until the draw call returns.

use std::ffi::c_void;

use q3_common::drop_error;
use q3_common::error::Q3Result;
use q3_shared::com_printf;
use q3_shared::math::Vec3;
use q3_shared::surfaceflags::{SURF_NODLIGHT, SURF_SKY};

use crate::qgl::{self, Gl};
use crate::{
    AlphaGen, Acff, ColorGen, FUNCTABLE_SIZE, FUNCTABLE_SIZE2, FogPass, GLS_DEPTHFUNC_EQUAL,
    GLS_DEPTHMASK_TRUE, GLS_DSTBLEND_ONE, GLS_DSTBLEND_ONE_MINUS_SRC_ALPHA, GLS_POLYMODE_LINE,
    GLS_SRCBLEND_DST_COLOR, GLS_SRCBLEND_ONE, GLS_SRCBLEND_SRC_ALPHA, ImageIndex,
    SHADER_MAX_INDEXES, SHADER_MAX_VERTEXES, ShaderIndex, StageIterator, TexCoordGen, TexMod,
    TrRenderer, sort,
};

/// `GLHW_PERMEDIA2` of `glHardwareType_t`.
const GLHW_PERMEDIA2: i32 = 4;

/// The statics of tr_shade.c, plus the back end's scratch state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ShadeModState {
    /// `setArraysOnce`.
    pub set_arrays_once: bool,
    /// `tess.shader` has been set by `RB_BeginSurface` (C starts with a
    /// NULL shader; `RB_StretchPic` compares against it).
    pub has_shader: bool,
    /// `glState.faceCulling = -1`: the next `GL_Cull` must set the state
    /// (`CullType` has no invalid value).
    pub cull_invalid: bool,
    /// An ERR_DROP raised inside a function that can't return one
    /// (`TableForFunc`); `rb_end_surface` returns it.
    pub pending_error: Option<String>,
    /// `RB_CalcFogTexCoords` scratch (the fog modulate functions).
    pub fog_tex_coords: Vec<[f32; 2]>,
    /// `ProjectDlightTexture`: `texCoordsArray`.
    pub dlight_tex_coords: Vec<[f32; 2]>,
    /// `ProjectDlightTexture`: `colorArray`.
    pub dlight_colors: Vec<[u8; 4]>,
    /// `ProjectDlightTexture`: `clipBits`.
    pub dlight_clip_bits: Vec<u8>,
    /// `ProjectDlightTexture`: `hitIndexes`.
    pub dlight_hit_indexes: Vec<u32>,
}

/// Which `element` function `R_DrawStripElements` calls.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ArrayElement {
    /// `qglArrayElement`.
    Gl,
    /// `R_ArrayElementDiscrete`.
    Discrete,
}

/// The `glDrawElements` primitive mode of `R_DrawElements`: `r_primitives`
/// (0 = triangles with compiled vertex arrays, strips without).
pub fn primitives_mode(r_primitives: i32, have_compiled_vertex_array: bool) -> i32 {
    if r_primitives == 0 {
        if have_compiled_vertex_array { 2 } else { 1 }
    } else {
        r_primitives
    }
}

/// Contiguous triangle runs emitted by `R_DrawStripElements`.
fn triangle_strips(indexes: &[u32]) -> impl Iterator<Item = &[[u32; 3]]> {
    let (mut triangles, _) = indexes.as_chunks::<3>();
    std::iter::from_fn(move || {
        let (mut last, rest) = triangles.split_first()?;
        let mut length = 1;
        for tri in rest {
            let continues = if length % 2 == 1 {
                tri[0] == last[2] && tri[1] == last[1]
            } else {
                last[2] == tri[1] && last[0] == tri[0]
            };
            if !continues {
                break;
            }
            length += 1;
            last = tri;
        }
        let (strip, remaining) = triangles.split_at(length);
        triangles = remaining;
        Some(strip)
    })
}

/// Vertex order for each strip issued by `R_DrawStripElements`.
pub fn strip_elements(indexes: &[u32]) -> Vec<Vec<u32>> {
    triangle_strips(indexes).map(|strip| strip_vertices(strip).collect()).collect()
}

fn strip_vertices(strip: &[[u32; 3]]) -> impl Iterator<Item = u32> + '_ {
    strip[0].into_iter().chain(strip[1..].iter().map(|tri| tri[2]))
}

impl TrRenderer {
    /// `R_ArrayElementDiscrete`: for OpenGL conformance testing
    /// (`r_primitives 3`). Deviation: C passes 0 and 1 as the texture
    /// units of `glMultiTexCoord2fARB`; the real enums are used.
    fn r_array_element_discrete(&self, gl: &Gl, index: u32) {
        let i = index as usize;
        if i >= SHADER_MAX_VERTEXES {
            return;
        }
        let sv = &self.tess.svars;
        // SAFETY: the context is current while the back end runs; the
        // pointers are to arrays of `tess`.
        unsafe {
            gl.color4ubv(sv.colors[i].as_ptr());
            if self.gl_state.currenttmu != 0 {
                gl.multi_tex_coord2f_arb(qgl::GL_TEXTURE0_ARB, sv.texcoords[0][i][0], sv.texcoords[0][i][1]);
                gl.multi_tex_coord2f_arb(qgl::GL_TEXTURE1_ARB, sv.texcoords[1][i][0], sv.texcoords[1][i][1]);
            } else {
                gl.tex_coord2fv(sv.texcoords[0][i].as_ptr());
            }
            gl.vertex3fv(self.tess.xyz[i].as_ptr());
        }
    }

    /// `R_DrawStripElements`.
    fn r_draw_strip_elements(&self, gl: &Gl, indexes: &[u32], element: ArrayElement) {
        for strip in triangle_strips(indexes) {
            // SAFETY: current context; glArrayElement reads the enabled
            // arrays of `tess`.
            unsafe {
                gl.begin(qgl::GL_TRIANGLE_STRIP);
                for e in strip_vertices(strip) {
                    match element {
                        ArrayElement::Gl => gl.array_element(e as i32),
                        ArrayElement::Discrete => self.r_array_element_discrete(gl, e),
                    }
                }
                gl.end();
            }
        }
    }

    /// `R_DrawElements`: `glDrawElements` of triangles, or our own strip
    /// detection (`r_primitives`).
    pub fn r_draw_elements(&self, indexes: &[u32]) {
        let gl = self.gl();
        let primitives = primitives_mode(
            self.cvars.r_primitives.integer(),
            gl.compiled_vertex_array.is_some(),
        );

        match primitives {
            2 => {
                // SAFETY: current context; `indexes` outlives the call and
                // the enabled arrays cover every index (tess arrays).
                unsafe {
                    gl.draw_elements(
                        qgl::GL_TRIANGLES,
                        indexes.len() as i32,
                        qgl::GL_INDEX_TYPE,
                        indexes.as_ptr().cast(),
                    )
                };
            }
            1 => self.r_draw_strip_elements(&gl, indexes, ArrayElement::Gl),
            3 => self.r_draw_strip_elements(&gl, indexes, ArrayElement::Discrete),
            // anything else will cause no drawing
            _ => {}
        }
    }

    /// `R_DrawElements( tess.numIndexes, tess.indexes )`.
    fn r_draw_tess_elements(&self) {
        let n = self.tess.num_indexes.min(SHADER_MAX_INDEXES);
        self.r_draw_elements(&self.tess.indexes[..n]);
    }

    /// `GL_Bind` of a possibly NULL image (`GL_Bind: NULL image` warning,
    /// binds the default image).
    pub(crate) fn gl_bind_opt(&mut self, image: Option<ImageIndex>) {
        match image {
            Some(i) => self.gl_bind(i),
            None => {
                com_printf!("WARNING: GL_Bind: NULL image\n");
                self.gl_bind(self.tr.default_image);
            }
        }
    }

    /// `R_BindAnimatedImage`.
    ///
    /// ioq3 fix: the frame index is computed in 64 bits and wrapped
    /// without a negative modulus. `videoMap` bundles can't run the
    /// cinematic (`ri.CIN_RunCinematic`, see the crate docs): they bind
    /// their scratch image (`image[0]`) as it is.
    fn r_bind_animated_image(&mut self, stage: usize, unit: usize) {
        let bundle = &self.tr.shaders[self.tess.shader].stages[stage].bundle[unit];
        if bundle.is_video_map || bundle.num_image_animations <= 1 {
            self.gl_bind_opt(bundle.image[0]);
            return;
        }

        // it is necessary to do this messy calc to make sure animations line up
        // exactly with waveforms of the same frequency
        let mut index = (self.tess.shader_time
            * bundle.image_animation_speed as f64
            * FUNCTABLE_SIZE as f64) as i64;
        index >>= FUNCTABLE_SIZE2;

        if index < 0 {
            index = 0; // may happen with shader time offsets
        }
        let n = bundle.num_image_animations.min(bundle.image.len()) as i64;
        index %= n;

        self.gl_bind_opt(bundle.image[index as usize]);
    }

    /// `DrawTris`: draws triangle outlines for debugging.
    fn draw_tris(&mut self) -> Q3Result<()> {
        let gl = self.gl();
        self.gl_bind(self.tr.white_image);
        // SAFETY: current context.
        unsafe { gl.color3f(1.0, 1.0, 1.0) };

        self.gl_state(GLS_POLYMODE_LINE | GLS_DEPTHMASK_TRUE)?;
        // SAFETY: current context; `tess.xyz` never moves.
        unsafe {
            gl.depth_range(0.0, 0.0);

            gl.disable_client_state(qgl::GL_COLOR_ARRAY);
            gl.disable_client_state(qgl::GL_TEXTURE_COORD_ARRAY);

            gl.vertex_pointer(3, qgl::GL_FLOAT, 16, self.tess.xyz.as_ptr().cast()); // padded for SIMD

            gl.lock_arrays_ext(0, self.tess.num_vertexes as i32);
        }

        self.r_draw_tess_elements();

        // SAFETY: current context.
        unsafe {
            gl.unlock_arrays_ext();
            gl.depth_range(0.0, 1.0);
        }
        Ok(())
    }

    /// `DrawNormals`: draws vertex normals for debugging.
    fn draw_normals(&mut self) -> Q3Result<()> {
        let gl = self.gl();
        self.gl_bind(self.tr.white_image);
        // SAFETY: current context.
        unsafe {
            gl.color3f(1.0, 1.0, 1.0);
            gl.depth_range(0.0, 0.0); // never occluded
        }
        self.gl_state(GLS_POLYMODE_LINE | GLS_DEPTHMASK_TRUE)?;

        // SAFETY: current context; the vertex pointers are to locals and
        // `tess` arrays.
        unsafe {
            gl.begin(qgl::GL_LINES);
            for i in 0..self.tess.num_vertexes {
                let xyz = self.tess.xyz[i];
                let n = self.tess.normal[i];
                gl.vertex3fv(xyz.as_ptr());
                let temp = Vec3::new(xyz[0], xyz[1], xyz[2]).ma(2.0, Vec3::new(n[0], n[1], n[2]));
                gl.vertex3fv(temp.0.as_ptr());
            }
            gl.end();

            gl.depth_range(0.0, 1.0);
        }
        Ok(())
    }

    /// `RB_BeginSurface`: starts batching surfaces for `shader` (following
    /// its remap) with fog `fog_num`.
    pub fn rb_begin_surface(&mut self, shader: ShaderIndex, fog_num: i32) {
        let state = self.tr.shaders[shader].remapped_shader.unwrap_or(shader);
        let sh = &self.tr.shaders[state];

        self.tess.num_indexes = 0;
        self.tess.num_vertexes = 0;
        self.tess.shader = state;
        self.tess.fog_num = fog_num;
        self.tess.dlight_bits = 0; // will be OR'd in by surface functions
        self.tess.num_passes = sh.num_unfogged_passes;
        self.tess.current_stage_iterator = sh.optimal_stage_iterator;

        self.tess.shader_time = self.back_end.refdef.float_time - sh.time_offset as f64;
        if sh.clamp_time != 0.0 && self.tess.shader_time >= sh.clamp_time as f64 {
            self.tess.shader_time = sh.clamp_time as f64;
        }
        self.shade.has_shader = true;
    }

    /// `DrawMultitextured`: output = t0 * t1 or t0 + t1 (t0 = most
    /// upstream according to spec, t1 = most downstream).
    fn draw_multitextured(&mut self, stage: usize) -> Q3Result<()> {
        let gl = self.gl();
        let state_bits = self.tr.shaders[self.tess.shader].stages[stage].state_bits;

        self.gl_state(state_bits)?;

        // this is an ugly hack to work around a GeForce driver
        // bug with multitexture and clip planes
        if self.back_end.view_parms.is_portal {
            // SAFETY: current context.
            unsafe { gl.polygon_mode(qgl::GL_FRONT_AND_BACK, qgl::GL_FILL) };
        }

        //
        // base
        //
        self.gl_select_texture(0)?;
        // SAFETY: current context; `tess.svars` never moves.
        unsafe {
            gl.tex_coord_pointer(2, qgl::GL_FLOAT, 0, self.tess.svars.texcoords[0].as_ptr().cast())
        };
        self.r_bind_animated_image(stage, 0);

        //
        // lightmap/secondary pass
        //
        self.gl_select_texture(1)?;
        // SAFETY: current context.
        unsafe {
            gl.enable(qgl::GL_TEXTURE_2D);
            gl.enable_client_state(qgl::GL_TEXTURE_COORD_ARRAY);
        }

        if self.cvars.r_lightmap.integer() != 0 {
            self.gl_tex_env(qgl::GL_REPLACE)?;
        } else {
            self.gl_tex_env(self.tr.shaders[self.tess.shader].multitexture_env)?;
        }

        // SAFETY: as above.
        unsafe {
            gl.tex_coord_pointer(2, qgl::GL_FLOAT, 0, self.tess.svars.texcoords[1].as_ptr().cast())
        };

        self.r_bind_animated_image(stage, 1);

        self.r_draw_tess_elements();

        //
        // disable texturing on TEXTURE1, then select TEXTURE0
        //
        // SAFETY: current context.
        unsafe { gl.disable(qgl::GL_TEXTURE_2D) };

        self.gl_select_texture(0)
    }

    /// `ProjectDlightTexture`: dynamic lighting with another rendering
    /// pass.
    ///
    /// ioq3 fix: with `r_dlightBacks 0`, vertexes facing away from the
    /// light are fully clipped (the default 1 behaves as retail).
    fn project_dlight_texture(&mut self) -> Q3Result<()> {
        let num_dlights = self.back_end.refdef.num_dlights;
        if num_dlights == 0 {
            return Ok(());
        }
        let gl = self.gl();

        let mut tex_coords = std::mem::take(&mut self.shade.dlight_tex_coords);
        let mut colors = std::mem::take(&mut self.shade.dlight_colors);
        let mut clip_bits = std::mem::take(&mut self.shade.dlight_clip_bits);
        let mut hit_indexes = std::mem::take(&mut self.shade.dlight_hit_indexes);
        tex_coords.resize(SHADER_MAX_VERTEXES, [0.0; 2]);
        colors.resize(SHADER_MAX_VERTEXES, [0; 4]);
        clip_bits.resize(SHADER_MAX_VERTEXES, 0);
        hit_indexes.resize(SHADER_MAX_INDEXES, 0);

        let dlight_backs = self.cvars.r_dlight_backs.integer() != 0;
        let mut result = Ok(());

        for l in 0..num_dlights {
            if self.tess.dlight_bits & (1 << l) == 0 {
                continue; // this surface definitely doesn't have any of this light
            }

            let Some(&dl) = self.back_end_data.dlights.get(self.back_end.refdef.first_dlight + l)
            else {
                break;
            };
            let origin = dl.transformed;
            let radius = dl.radius;
            let scale = 1.0f32 / radius;

            let float_color = [dl.color[0] * 255.0, dl.color[1] * 255.0, dl.color[2] * 255.0];

            let nv = self.tess.num_vertexes;
            for i in 0..nv {
                let xyz = self.tess.xyz[i];
                let mut dist = origin - Vec3::new(xyz[0], xyz[1], xyz[2]);
                let mut clip = 0u8;
                let modulate;

                self.back_end.pc.c_dlight_vertexes += 1;

                let tc = &mut tex_coords[i];
                tc[0] = 0.5f32 + dist[0] * scale;
                tc[1] = 0.5f32 + dist[1] * scale;

                let n = self.tess.normal[i];
                if !dlight_backs && dist[0] * n[0] + dist[1] * n[1] + dist[2] * n[2] < 0.0 {
                    clip = 63;
                    modulate = 0.0f32;
                } else {
                    if tc[0] < 0.0 {
                        clip |= 1;
                    } else if tc[0] > 1.0 {
                        clip |= 2;
                    }
                    if tc[1] < 0.0 {
                        clip |= 4;
                    } else if tc[1] > 1.0 {
                        clip |= 8;
                    }
                    // modulate the strength based on the height and color
                    if dist[2] > radius {
                        clip |= 16;
                        modulate = 0.0;
                    } else if dist[2] < -radius {
                        clip |= 32;
                        modulate = 0.0;
                    } else {
                        dist[2] = dist[2].abs();
                        if dist[2] < radius * 0.5f32 {
                            modulate = 1.0;
                        } else {
                            modulate = 2.0f32 * (radius - dist[2]) * scale;
                        }
                    }
                }
                clip_bits[i] = clip;

                colors[i] = [
                    (float_color[0] * modulate) as i32 as u8,
                    (float_color[1] * modulate) as i32 as u8,
                    (float_color[2] * modulate) as i32 as u8,
                    255,
                ];
            }

            // build a list of triangles that need light
            let mut num_indexes = 0;
            let ni = self.tess.num_indexes.min(SHADER_MAX_INDEXES);
            let mut i = 0;
            while i + 2 < ni {
                let a = self.tess.indexes[i];
                let b = self.tess.indexes[i + 1];
                let c = self.tess.indexes[i + 2];
                i += 3;
                // ioq3-style bounds safety on the index data
                let bits = |x: u32| clip_bits.get(x as usize).copied().unwrap_or(63);
                if bits(a) & bits(b) & bits(c) != 0 {
                    continue; // not lighted
                }
                hit_indexes[num_indexes] = a;
                hit_indexes[num_indexes + 1] = b;
                hit_indexes[num_indexes + 2] = c;
                num_indexes += 3;
            }

            if num_indexes == 0 {
                continue;
            }

            // SAFETY: current context; the scratch arrays live until the
            // draw call below returns.
            unsafe {
                gl.enable_client_state(qgl::GL_TEXTURE_COORD_ARRAY);
                gl.tex_coord_pointer(2, qgl::GL_FLOAT, 0, tex_coords.as_ptr().cast());

                gl.enable_client_state(qgl::GL_COLOR_ARRAY);
                gl.color_pointer(4, qgl::GL_UNSIGNED_BYTE, 0, colors.as_ptr().cast());
            }

            self.gl_bind(self.tr.dlight_image);
            // include GLS_DEPTHFUNC_EQUAL so alpha tested surfaces don't add light
            // where they aren't rendered
            let bits = if dl.additive {
                GLS_SRCBLEND_ONE | GLS_DSTBLEND_ONE | GLS_DEPTHFUNC_EQUAL
            } else {
                GLS_SRCBLEND_DST_COLOR | GLS_DSTBLEND_ONE | GLS_DEPTHFUNC_EQUAL
            };
            if let Err(e) = self.gl_state(bits) {
                result = Err(e);
                break;
            }
            self.r_draw_elements(&hit_indexes[..num_indexes]);
            self.back_end.pc.c_total_indexes += num_indexes as i32;
            self.back_end.pc.c_dlight_indexes += num_indexes as i32;
        }

        self.shade.dlight_tex_coords = tex_coords;
        self.shade.dlight_colors = colors;
        self.shade.dlight_clip_bits = clip_bits;
        self.shade.dlight_hit_indexes = hit_indexes;
        result
    }

    /// The packed fog color of `tess.fog_num` (`fog->colorInt`); 0 if
    /// there is no such fog.
    fn tess_fog_color(&self) -> [u8; 4] {
        self.tr
            .world
            .as_deref()
            .and_then(|w| w.fogs.get(self.tess.fog_num as usize))
            .map(|f| f.color_int.to_le_bytes())
            .unwrap_or([0; 4])
    }

    /// `RB_FogPass`: blends a fog texture on top of everything else.
    fn rb_fog_pass(&mut self) -> Q3Result<()> {
        let gl = self.gl();
        // SAFETY: current context; `tess.svars` never moves.
        unsafe {
            gl.enable_client_state(qgl::GL_COLOR_ARRAY);
            gl.color_pointer(4, qgl::GL_UNSIGNED_BYTE, 0, self.tess.svars.colors.as_ptr().cast());

            gl.enable_client_state(qgl::GL_TEXTURE_COORD_ARRAY);
            gl.tex_coord_pointer(2, qgl::GL_FLOAT, 0, self.tess.svars.texcoords[0].as_ptr().cast());
        }

        let color = self.tess_fog_color();
        let n = self.tess.num_vertexes;
        self.tess.svars.colors[..n].fill(color);

        self.rb_calc_fog_tex_coords(0);

        self.gl_bind(self.tr.fog_image);

        if self.tr.shaders[self.tess.shader].fog_pass == FogPass::Equal {
            self.gl_state(GLS_SRCBLEND_SRC_ALPHA | GLS_DSTBLEND_ONE_MINUS_SRC_ALPHA | GLS_DEPTHFUNC_EQUAL)?;
        } else {
            self.gl_state(GLS_SRCBLEND_SRC_ALPHA | GLS_DSTBLEND_ONE_MINUS_SRC_ALPHA)?;
        }

        self.r_draw_tess_elements();
        Ok(())
    }

    /// `ComputeColors`: the rgbGen, alphaGen and fog adjustment of stage
    /// `stage` of `tess.shader` into `tess.svars.colors`.
    pub fn compute_colors(&mut self, stage: usize) {
        let st = &self.tr.shaders[self.tess.shader].stages[stage];
        let (rgb_gen, alpha_gen, constant_color) = (st.rgb_gen, st.alpha_gen, st.constant_color);
        let (rgb_wave, alpha_wave, acff) = (st.rgb_wave, st.alpha_wave, st.adjust_colors_for_fog);
        let n = self.tess.num_vertexes;
        let identity_light = self.tr.identity_light;

        //
        // rgbGen
        //
        match rgb_gen {
            ColorGen::Identity => self.tess.svars.colors[..n].fill([0xff; 4]),
            ColorGen::IdentityLighting | ColorGen::Bad => {
                let b = self.tr.identity_light_byte as u8;
                self.tess.svars.colors[..n].fill([b; 4]);
            }
            ColorGen::LightingDiffuse => self.rb_calc_diffuse_color(),
            ColorGen::ExactVertex => {
                let tess = &mut *self.tess;
                tess.svars.colors[..n].copy_from_slice(&tess.vertex_colors[..n]);
            }
            ColorGen::Const => self.tess.svars.colors[..n].fill(constant_color),
            ColorGen::Vertex => {
                let tess = &mut *self.tess;
                if identity_light == 1.0 {
                    tess.svars.colors[..n].copy_from_slice(&tess.vertex_colors[..n]);
                } else {
                    for i in 0..n {
                        let v = tess.vertex_colors[i];
                        let c = &mut tess.svars.colors[i];
                        c[0] = (v[0] as f32 * identity_light) as u8;
                        c[1] = (v[1] as f32 * identity_light) as u8;
                        c[2] = (v[2] as f32 * identity_light) as u8;
                        c[3] = v[3];
                    }
                }
            }
            ColorGen::OneMinusVertex => {
                let tess = &mut *self.tess;
                for i in 0..n {
                    let v = tess.vertex_colors[i];
                    let c = &mut tess.svars.colors[i];
                    for k in 0..3 {
                        c[k] = if identity_light == 1.0 {
                            255 - v[k]
                        } else {
                            ((255 - v[k]) as f32 * identity_light) as u8
                        };
                    }
                }
            }
            ColorGen::Fog => {
                let color = self.tess_fog_color();
                self.tess.svars.colors[..n].fill(color);
            }
            ColorGen::Waveform => self.rb_calc_wave_color(&rgb_wave),
            ColorGen::Entity => self.rb_calc_color_from_entity(),
            ColorGen::OneMinusEntity => self.rb_calc_color_from_one_minus_entity(),
        }

        //
        // alphaGen
        //
        match alpha_gen {
            AlphaGen::Skip => {}
            AlphaGen::Identity => {
                if rgb_gen != ColorGen::Identity
                    && ((rgb_gen == ColorGen::Vertex && identity_light != 1.0)
                        || rgb_gen != ColorGen::Vertex)
                {
                    for c in &mut self.tess.svars.colors[..n] {
                        c[3] = 0xff;
                    }
                }
            }
            AlphaGen::Const => {
                if rgb_gen != ColorGen::Const {
                    for c in &mut self.tess.svars.colors[..n] {
                        c[3] = constant_color[3];
                    }
                }
            }
            AlphaGen::Waveform => self.rb_calc_wave_alpha(&alpha_wave),
            AlphaGen::LightingSpecular => self.rb_calc_specular_alpha(),
            AlphaGen::Entity => self.rb_calc_alpha_from_entity(),
            AlphaGen::OneMinusEntity => self.rb_calc_alpha_from_one_minus_entity(),
            AlphaGen::Vertex => {
                if rgb_gen != ColorGen::Vertex {
                    let tess = &mut *self.tess;
                    for i in 0..n {
                        tess.svars.colors[i][3] = tess.vertex_colors[i][3];
                    }
                }
            }
            AlphaGen::OneMinusVertex => {
                let tess = &mut *self.tess;
                for i in 0..n {
                    tess.svars.colors[i][3] = 255 - tess.vertex_colors[i][3];
                }
            }
            AlphaGen::Portal => {
                let view_origin = self.back_end.view_parms.ori.origin;
                let portal_range = self.tr.shaders[self.tess.shader].portal_range;
                let tess = &mut *self.tess;
                for i in 0..n {
                    let x = tess.xyz[i];
                    let v = Vec3::new(x[0], x[1], x[2]) - view_origin;
                    let mut len = v.length();

                    len /= portal_range;

                    let alpha = if len < 0.0 {
                        0
                    } else if len > 1.0 {
                        0xff
                    } else {
                        (len * 255.0) as u8
                    };

                    tess.svars.colors[i][3] = alpha;
                }
            }
        }

        //
        // fog adjustment for colors to fade out as fog increases
        //
        if self.tess.fog_num != 0 {
            match acff {
                Acff::ModulateRgb => self.rb_calc_modulate_colors_by_fog(),
                Acff::ModulateAlpha => self.rb_calc_modulate_alphas_by_fog(),
                Acff::ModulateRgba => self.rb_calc_modulate_rgbas_by_fog(),
                Acff::None => {}
            }
        }
    }

    /// `ComputeTexCoords`: the tcGen and tcMods of stage `stage` of
    /// `tess.shader` into `tess.svars.texcoords`.
    pub fn compute_tex_coords(&mut self, stage: usize) {
        let n = self.tess.num_vertexes;
        for b in 0..crate::NUM_TEXTURE_BUNDLES {
            let bundle = &self.tr.shaders[self.tess.shader].stages[stage].bundle[b];
            let (tc_gen, tc_gen_vectors, num_tex_mods) =
                (bundle.tc_gen, bundle.tc_gen_vectors, bundle.tex_mods.len());

            //
            // generate the texture coordinates
            //
            match tc_gen {
                TexCoordGen::Identity => self.tess.svars.texcoords[b][..n].fill([0.0; 2]),
                TexCoordGen::Texture => {
                    let tess = &mut *self.tess;
                    for i in 0..n {
                        tess.svars.texcoords[b][i] = tess.tex_coords[i][0];
                    }
                }
                TexCoordGen::Lightmap => {
                    let tess = &mut *self.tess;
                    for i in 0..n {
                        tess.svars.texcoords[b][i] = tess.tex_coords[i][1];
                    }
                }
                TexCoordGen::Vector => {
                    let tess = &mut *self.tess;
                    for i in 0..n {
                        let x = tess.xyz[i];
                        let v = Vec3::new(x[0], x[1], x[2]);
                        tess.svars.texcoords[b][i] = [v.dot(tc_gen_vectors[0]), v.dot(tc_gen_vectors[1])];
                    }
                }
                TexCoordGen::Fog => self.rb_calc_fog_tex_coords(b),
                TexCoordGen::EnvironmentMapped => self.rb_calc_environment_tex_coords(b),
                TexCoordGen::Bad => return,
            }

            //
            // alter texture coordinates
            //
            for tm in 0..num_tex_mods {
                let tmi = self.tr.shaders[self.tess.shader].stages[stage].bundle[b].tex_mods[tm];
                match tmi.kind {
                    TexMod::None => break,
                    TexMod::Turbulent => self.rb_calc_turbulent_tex_coords(&tmi.wave, b),
                    TexMod::EntityTranslate => {
                        let scroll = self.entity(self.back_end.current_entity).e.shader_tex_coord;
                        self.rb_calc_scroll_tex_coords(scroll, b);
                    }
                    TexMod::Scroll => self.rb_calc_scroll_tex_coords(tmi.scroll, b),
                    TexMod::Scale => self.rb_calc_scale_tex_coords(tmi.scale, b),
                    TexMod::Stretch => self.rb_calc_stretch_tex_coords(&tmi.wave, b),
                    TexMod::Transform => self.rb_calc_transform_tex_coords(&tmi, b),
                    TexMod::Rotate => self.rb_calc_rotate_tex_coords(tmi.rotate_speed, b),
                }
            }
        }
    }

    /// `RB_IterateStagesGeneric`.
    fn rb_iterate_stages_generic(&mut self) -> Q3Result<()> {
        let gl = self.gl();
        let num_stages = self.tr.shaders[self.tess.shader].stages.len();
        for stage in 0..num_stages {
            self.compute_colors(stage);
            self.compute_tex_coords(stage);

            if !self.shade.set_arrays_once {
                // SAFETY: current context; `tess.svars` never moves.
                unsafe {
                    gl.enable_client_state(qgl::GL_COLOR_ARRAY);
                    gl.color_pointer(4, qgl::GL_UNSIGNED_BYTE, 0, self.tess.svars.colors.as_ptr().cast());
                }
            }

            let st = &self.tr.shaders[self.tess.shader].stages[stage];
            let multi = st.bundle[1].image[0].is_some();
            let vertex_lightmap = st.bundle[0].vertex_lightmap;
            let is_lightmap = st.bundle[0].is_lightmap || st.bundle[1].is_lightmap;
            let state_bits = st.state_bits;

            //
            // do multitexture
            //
            if multi {
                self.draw_multitextured(stage)?;
            } else {
                if !self.shade.set_arrays_once {
                    // SAFETY: as above.
                    unsafe {
                        gl.tex_coord_pointer(
                            2,
                            qgl::GL_FLOAT,
                            0,
                            self.tess.svars.texcoords[0].as_ptr().cast::<c_void>(),
                        )
                    };
                }

                //
                // set state
                //
                let cv = &self.cvars;
                if vertex_lightmap
                    && ((cv.r_vertex_light.integer() != 0 && cv.r_ui_full_screen.integer() == 0)
                        || self.gl_config.hardware_type == GLHW_PERMEDIA2)
                    && cv.r_lightmap.integer() != 0
                {
                    self.gl_bind(self.tr.white_image);
                } else {
                    self.r_bind_animated_image(stage, 0);
                }

                self.gl_state(state_bits)?;

                //
                // draw
                //
                self.r_draw_tess_elements();
            }
            // allow skipping out to show just lightmaps during development
            if self.cvars.r_lightmap.integer() != 0 && (is_lightmap || vertex_lightmap) {
                break;
            }
        }
        Ok(())
    }

    /// `tess.dlightBits && tess.shader->sort <= SS_OPAQUE`.
    fn tess_needs_dlights(&self) -> bool {
        self.tess.dlight_bits != 0 && self.tr.shaders[self.tess.shader].sort <= sort::SS_OPAQUE
    }

    /// `tess.fogNum && tess.shader->fogPass`.
    fn tess_needs_fog_pass(&self) -> bool {
        self.tess.fog_num != 0 && self.tr.shaders[self.tess.shader].fog_pass != FogPass::None
    }

    /// `RB_StageIteratorGeneric`.
    pub fn rb_stage_iterator_generic(&mut self) -> Q3Result<()> {
        let gl = self.gl();

        self.rb_deform_tess_geometry();

        let sh = &self.tr.shaders[self.tess.shader];
        let (cull_type, polygon_offset, multitexture_env) =
            (sh.cull_type, sh.polygon_offset, sh.multitexture_env);

        //
        // set face culling appropriately
        //
        self.gl_cull(cull_type);

        // set polygon offset if necessary
        if polygon_offset {
            // SAFETY: current context.
            unsafe {
                gl.enable(qgl::GL_POLYGON_OFFSET_FILL);
                gl.polygon_offset(self.cvars.r_offset_factor.value(), self.cvars.r_offset_units.value());
            }
        }

        //
        // if there is only a single pass then we can enable color
        // and texture arrays before we compile, otherwise we need
        // to avoid compiling those arrays since they will change
        // during multipass rendering
        //
        // SAFETY (all blocks below): current context; the pointers are to
        // the arrays of the boxed `tess`, which never move.
        if self.tess.num_passes > 1 || multitexture_env != 0 {
            self.shade.set_arrays_once = false;
            unsafe {
                gl.disable_client_state(qgl::GL_COLOR_ARRAY);
                gl.disable_client_state(qgl::GL_TEXTURE_COORD_ARRAY);
            }
        } else {
            self.shade.set_arrays_once = true;
            unsafe {
                gl.enable_client_state(qgl::GL_COLOR_ARRAY);
                gl.color_pointer(4, qgl::GL_UNSIGNED_BYTE, 0, self.tess.svars.colors.as_ptr().cast());

                gl.enable_client_state(qgl::GL_TEXTURE_COORD_ARRAY);
                gl.tex_coord_pointer(2, qgl::GL_FLOAT, 0, self.tess.svars.texcoords[0].as_ptr().cast());
            }
        }

        //
        // lock XYZ
        //
        unsafe {
            gl.vertex_pointer(3, qgl::GL_FLOAT, 16, self.tess.xyz.as_ptr().cast()); // padded for SIMD
            gl.lock_arrays_ext(0, self.tess.num_vertexes as i32);
        }

        //
        // enable color and texcoord arrays after the lock if necessary
        //
        if !self.shade.set_arrays_once {
            unsafe {
                gl.enable_client_state(qgl::GL_TEXTURE_COORD_ARRAY);
                gl.enable_client_state(qgl::GL_COLOR_ARRAY);
            }
        }

        //
        // call shader function
        //
        let result = self.rb_iterate_stages_generic().and_then(|()| {
            //
            // now do any dynamic lighting needed
            //
            if self.tess_needs_dlights()
                && self.tr.shaders[self.tess.shader].surface_flags & (SURF_NODLIGHT | SURF_SKY) == 0
            {
                self.project_dlight_texture()?;
            }

            //
            // now do fog
            //
            if self.tess_needs_fog_pass() {
                self.rb_fog_pass()?;
            }
            Ok(())
        });

        //
        // unlock arrays
        //
        unsafe { gl.unlock_arrays_ext() };

        //
        // reset polygon offset
        //
        if polygon_offset {
            unsafe { gl.disable(qgl::GL_POLYGON_OFFSET_FILL) };
        }
        result
    }

    /// `RB_StageIteratorVertexLitTexture`.
    pub fn rb_stage_iterator_vertex_lit_texture(&mut self) -> Q3Result<()> {
        let gl = self.gl();

        //
        // compute colors
        //
        self.rb_calc_diffuse_color();

        //
        // set face culling appropriately
        //
        self.gl_cull(self.tr.shaders[self.tess.shader].cull_type);

        //
        // set arrays and lock
        //
        // SAFETY: current context; `tess` arrays never move.
        unsafe {
            gl.enable_client_state(qgl::GL_COLOR_ARRAY);
            gl.enable_client_state(qgl::GL_TEXTURE_COORD_ARRAY);

            gl.color_pointer(4, qgl::GL_UNSIGNED_BYTE, 0, self.tess.svars.colors.as_ptr().cast());
            gl.tex_coord_pointer(2, qgl::GL_FLOAT, 16, self.tess.tex_coords.as_ptr().cast());
            gl.vertex_pointer(3, qgl::GL_FLOAT, 16, self.tess.xyz.as_ptr().cast());

            gl.lock_arrays_ext(0, self.tess.num_vertexes as i32);
        }

        //
        // call special shade routine
        //
        self.r_bind_animated_image(0, 0);
        let result = self
            .gl_state(self.tr.shaders[self.tess.shader].stages[0].state_bits)
            .and_then(|()| {
                self.r_draw_tess_elements();

                //
                // now do any dynamic lighting needed
                //
                if self.tess_needs_dlights() {
                    self.project_dlight_texture()?;
                }

                //
                // now do fog
                //
                if self.tess_needs_fog_pass() {
                    self.rb_fog_pass()?;
                }
                Ok(())
            });

        //
        // unlock arrays
        //
        // SAFETY: current context.
        unsafe { gl.unlock_arrays_ext() };
        result
    }

    /// `RB_StageIteratorLightmappedMultitexture`.
    pub fn rb_stage_iterator_lightmapped_multitexture(&mut self) -> Q3Result<()> {
        let gl = self.gl();

        //
        // set face culling appropriately
        //
        self.gl_cull(self.tr.shaders[self.tess.shader].cull_type);

        //
        // set color, pointers, and lock
        //
        self.gl_state(crate::GLS_DEFAULT)?;
        // SAFETY (all blocks below): current context; `tess` arrays never
        // move.
        unsafe {
            gl.vertex_pointer(3, qgl::GL_FLOAT, 16, self.tess.xyz.as_ptr().cast());

            gl.enable_client_state(qgl::GL_COLOR_ARRAY);
            gl.color_pointer(4, qgl::GL_UNSIGNED_BYTE, 0, self.tess.constant_color255.as_ptr().cast());
        }

        //
        // select base stage
        //
        self.gl_select_texture(0)?;

        unsafe { gl.enable_client_state(qgl::GL_TEXTURE_COORD_ARRAY) };
        self.r_bind_animated_image(0, 0);
        unsafe { gl.tex_coord_pointer(2, qgl::GL_FLOAT, 16, self.tess.tex_coords.as_ptr().cast()) };

        //
        // configure second stage
        //
        self.gl_select_texture(1)?;
        unsafe { gl.enable(qgl::GL_TEXTURE_2D) };
        if self.cvars.r_lightmap.integer() != 0 {
            self.gl_tex_env(qgl::GL_REPLACE)?;
        } else {
            self.gl_tex_env(qgl::GL_MODULATE)?;
        }
        self.r_bind_animated_image(0, 1);
        unsafe {
            gl.enable_client_state(qgl::GL_TEXTURE_COORD_ARRAY);
            // texCoords[0][1]: the lightmap coordinates, 2 floats in
            let lm = self.tess.tex_coords.as_ptr().cast::<f32>().add(2);
            gl.tex_coord_pointer(2, qgl::GL_FLOAT, 16, lm.cast());

            //
            // lock arrays
            //
            gl.lock_arrays_ext(0, self.tess.num_vertexes as i32);
        }

        self.r_draw_tess_elements();

        //
        // disable texturing on TEXTURE1, then select TEXTURE0
        //
        unsafe {
            gl.disable(qgl::GL_TEXTURE_2D);
            gl.disable_client_state(qgl::GL_TEXTURE_COORD_ARRAY);
        }

        let result = self.gl_select_texture(0).and_then(|()| {
            //
            // now do any dynamic lighting needed
            //
            if self.tess_needs_dlights() {
                self.project_dlight_texture()?;
            }

            //
            // now do fog
            //
            if self.tess_needs_fog_pass() {
                self.rb_fog_pass()?;
            }
            Ok(())
        });

        //
        // unlock arrays
        //
        unsafe { gl.unlock_arrays_ext() };
        result
    }

    /// Calls the stage iterator `it` (the C function pointer
    /// `tess.currentStageIteratorFunc`; `Sky` is in tr_sky).
    pub fn rb_run_stage_iterator(&mut self, it: StageIterator) -> Q3Result<()> {
        match it {
            StageIterator::Generic => self.rb_stage_iterator_generic(),
            StageIterator::Sky => self.rb_stage_iterator_sky(),
            StageIterator::VertexLitTexture => self.rb_stage_iterator_vertex_lit_texture(),
            StageIterator::LightmappedMultitexture => {
                self.rb_stage_iterator_lightmapped_multitexture()
            }
        }
    }

    /// `RB_EndSurface`: draws the batch with the shader's stage iterator
    /// (and shadows, `r_showtris`, `r_shownormals`). ERR_DROP if the batch
    /// overflowed, or for an invalid wave function (see tr_shade_calc).
    ///
    /// Without GL, a [`TessSink`](crate::TessSink) (our extension) gets
    /// the batch in place of the stage iterators and the GL debug drawing;
    /// that includes the stencil shadow batches (`tess.shader ==
    /// tr.shadowShader`), which it must tell apart itself.
    pub fn rb_end_surface(&mut self) -> Q3Result<()> {
        if self.tess.num_indexes == 0 {
            return Ok(());
        }

        if self.tess.indexes[SHADER_MAX_INDEXES - 1] != 0 {
            drop_error!("RB_EndSurface() - SHADER_MAX_INDEXES hit");
        }
        if self.tess.xyz[SHADER_MAX_VERTEXES - 1][0] != 0.0 {
            drop_error!("RB_EndSurface() - SHADER_MAX_VERTEXES hit");
        }

        let sink = self.gl.is_none() && self.tess_sink.is_some();
        if self.tess.shader == self.tr.shadow_shader {
            if sink {
                return self.rb_flush_tess_sink();
            }
            let r = self.rb_shadow_tess_end();
            // (C returns without clearing; the next RB_BeginSurface does)
            return r;
        }

        // for debugging of sort order issues, stop rendering after a given sort value
        let debug_sort = self.cvars.r_debug_sort.integer();
        if debug_sort != 0 && (debug_sort as f32) < self.tr.shaders[self.tess.shader].sort {
            return Ok(());
        }

        //
        // update performance counters
        //
        let pc = &mut self.back_end.pc;
        pc.c_shaders += 1;
        pc.c_vertexes += self.tess.num_vertexes as i32;
        pc.c_indexes += self.tess.num_indexes as i32;
        pc.c_total_indexes += (self.tess.num_indexes * self.tess.num_passes) as i32;

        //
        // call off to shader specific tess end function
        //
        if sink {
            let r = self.rb_flush_tess_sink();
            if let Some(e) = self.shade.pending_error.take() {
                self.tess.num_indexes = 0;
                drop_error!("{e}");
            }
            self.tess.num_indexes = 0;
            return r;
        }
        let it = self.tess.current_stage_iterator;
        self.rb_run_stage_iterator(it)?;

        if let Some(e) = self.shade.pending_error.take() {
            self.tess.num_indexes = 0;
            drop_error!("{e}");
        }

        //
        // draw debugging stuff
        //
        if self.cvars.r_showtris.integer() != 0 {
            self.draw_tris()?;
        }
        if self.cvars.r_shownormals.integer() != 0 {
            self.draw_normals()?;
        }
        // clear shader so we can tell we don't have any unclosed surfaces
        self.tess.num_indexes = 0;
        Ok(())
    }

    /// Hands the batch to the [`TessSink`](crate::TessSink) (our
    /// extension), taken out of the renderer for the call.
    fn rb_flush_tess_sink(&mut self) -> Q3Result<()> {
        let Some(mut sink) = self.tess_sink.take() else { return Ok(()) };
        let r = sink.flush(self);
        self.tess_sink = Some(sink);
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tr_shade_calc::tests::renderer;
    use crate::{GenFunc, Shader, ShaderStage, TexModInfo, WaveForm};

    #[test]
    fn strips() {
        // two triangles sharing an edge in strip order make one strip
        assert_eq!(strip_elements(&[0, 1, 2, 2, 1, 3]), vec![vec![0, 1, 2, 3]]);
        // a third continues on the even rule
        assert_eq!(strip_elements(&[0, 1, 2, 2, 1, 3, 2, 3, 4]), vec![vec![0, 1, 2, 3, 4]]);
        // unrelated triangles start new strips
        assert_eq!(strip_elements(&[0, 1, 2, 3, 4, 5]), vec![vec![0, 1, 2], vec![3, 4, 5]]);
        assert!(strip_elements(&[0, 1]).is_empty());
        assert_eq!(primitives_mode(0, true), 2);
        assert_eq!(primitives_mode(0, false), 1);
        assert_eq!(primitives_mode(3, true), 3);
    }

    #[test]
    fn begin_surface_follows_remap_and_clamps_time() {
        let mut r = renderer();
        r.tr.shaders.push(Shader {
            remapped_shader: Some(2),
            ..Default::default()
        });
        r.tr.shaders.push(Shader {
            time_offset: 1.0,
            clamp_time: 2.0,
            num_unfogged_passes: 3,
            optimal_stage_iterator: StageIterator::VertexLitTexture,
            ..Default::default()
        });
        r.back_end.refdef.float_time = 2.5;
        r.tess.num_indexes = 9;
        r.rb_begin_surface(1, 4);
        assert_eq!(r.tess.shader, 2);
        assert_eq!(r.tess.fog_num, 4);
        assert_eq!(r.tess.num_indexes, 0);
        assert_eq!(r.tess.num_passes, 3);
        assert_eq!(r.tess.current_stage_iterator, StageIterator::VertexLitTexture);
        assert_eq!(r.tess.shader_time, 1.5);
        r.back_end.refdef.float_time = 10.0;
        r.rb_begin_surface(2, 0);
        assert_eq!(r.tess.shader_time, 2.0);
    }

    #[test]
    fn stage_colors_and_tex_coords() {
        let mut r = renderer();
        let mut stage = ShaderStage {
            active: true,
            rgb_gen: ColorGen::Vertex,
            alpha_gen: AlphaGen::Identity,
            ..Default::default()
        };
        stage.bundle[0].tc_gen = TexCoordGen::Texture;
        stage.bundle[0].tex_mods = vec![
            TexModInfo { kind: TexMod::Scale, scale: [2.0, 2.0], ..Default::default() },
            TexModInfo { kind: TexMod::Scroll, scroll: [0.25, 0.0], ..Default::default() },
        ];
        stage.bundle[1].tc_gen = TexCoordGen::Lightmap;
        r.tr.shaders.push(Shader { stages: vec![stage], ..Default::default() });
        r.rb_begin_surface(1, 0);
        r.tess.num_vertexes = 2;
        r.tess.vertex_colors[0] = [200, 100, 50, 7];
        r.tess.tex_coords[0] = [[0.25, 0.5], [0.75, 0.125]];
        r.tess.shader_time = 1.0;

        r.compute_colors(0);
        // identity light 0.5, alpha forced to 255
        assert_eq!(r.tess.svars.colors[0], [100, 50, 25, 255]);
        r.compute_tex_coords(0);
        assert_eq!(r.tess.svars.texcoords[0][0], [0.75, 1.0]);
        assert_eq!(r.tess.svars.texcoords[1][0], [0.75, 0.125]);

        // waveform alpha and const color
        let st = &mut r.tr.shaders[1].stages[0];
        st.rgb_gen = ColorGen::Const;
        st.constant_color = [1, 2, 3, 4];
        st.alpha_gen = AlphaGen::Waveform;
        st.alpha_wave = WaveForm { func: GenFunc::Square, base: 0.0, amplitude: 1.0, phase: 0.0, frequency: 0.0 };
        r.compute_colors(0);
        assert_eq!(r.tess.svars.colors[1], [1, 2, 3, 255]);
    }
}
