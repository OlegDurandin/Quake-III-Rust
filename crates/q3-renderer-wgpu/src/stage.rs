//! Drawing a finished tessellator batch: the stage iterators of
//! `tr_shade.c` (`RB_StageIteratorGeneric`, `..._VertexLitTexture`,
//! `..._LightmappedMultitexture`), `RB_FogPass`, `ProjectDlightTexture`
//! and `DrawTris`, recording into the [`Frame`] instead of calling GL.
//!
//! The vertex math is the front end's (`rb_deform_tess_geometry`,
//! `compute_colors`, `compute_tex_coords`, `rb_calc_*`, tr_shade_calc);
//! each stage's result is copied into the frame's vertex buffer as
//! [`StageVertex`]es, and the batch's indexes are recorded once and shared
//! by its stages (`glDrawElements( tess.indexes )` for every pass).

use std::cell::RefCell;
use std::rc::Rc;

use q3_common::drop_error;
use q3_common::error::Q3Result;
use q3_renderer::qgl::GL_REPLACE;
use q3_renderer::{
    CullType, FUNCTABLE_SIZE, FUNCTABLE_SIZE2, FogPass, GLS_DEFAULT, GLS_DEPTHFUNC_EQUAL, GLS_DEPTHMASK_TRUE, GLS_DSTBLEND_ONE,
    GLS_DSTBLEND_ONE_MINUS_SRC_ALPHA, GLS_POLYMODE_LINE, GLS_SRCBLEND_DST_COLOR, GLS_SRCBLEND_ONE, GLS_SRCBLEND_SRC_ALPHA, ImageIndex,
    SHADER_MAX_INDEXES, StageIterator, TessSink, TrRenderer, sort,
};
use q3_shared::com_printf;
use q3_shared::math::Vec3;
use q3_shared::surfaceflags::{SURF_NODLIGHT, SURF_SKY};

use crate::frame::{Frame, TexBinding};
use crate::pipelines::{PipelineKey, SamplerKey, StageVertex, TexEnv, validate_blend_bits};

/// `GLHW_PERMEDIA2` of `glHardwareType_t`.
const GLHW_PERMEDIA2: i32 = 4;

/// The [`TessSink`] of the wgpu renderer: records each batch's draws into
/// the frame it shares with the [`WgpuBackend`](crate::WgpuBackend).
pub struct WgpuTessSink {
    frame: Rc<RefCell<Frame>>,
    /// `ProjectDlightTexture` scratch: `texCoordsArray`, `colorArray`,
    /// `clipBits`, `hitIndexes`.
    dlight_tex_coords: Vec<[f32; 2]>,
    dlight_colors: Vec<[u8; 4]>,
    dlight_clip_bits: Vec<u8>,
    dlight_hit_indexes: Vec<u32>,
}

/// Where a stage's vertex attributes come from.
#[derive(Clone, Copy)]
enum Source {
    /// `tess.svars.texcoords[0]`, `[1]` and `tess.svars.colors`
    /// (`RB_StageIteratorGeneric`, `RB_FogPass`).
    Svars,
    /// `tess.texCoords[i][0]`, `[1]` and `tess.svars.colors`
    /// (`RB_StageIteratorVertexLitTexture`).
    TessTexCoordsSvarsColors,
    /// `tess.texCoords[i][0]`, `[1]` and `tess.constantColor255`
    /// (`RB_StageIteratorLightmappedMultitexture`).
    TessTexCoordsWhite,
}

/// `GL_Bind`: `image` (the default image if invalid; the dlight image
/// with `r_nobind`) sampled as its upload asks.
fn bind(tr: &mut TrRenderer, frame: &Frame, image: ImageIndex) -> TexBinding {
    let mut image = if image < tr.tr.images.len() {
        image
    } else {
        com_printf!("WARNING: GL_Bind: NULL image\n");
        tr.tr.default_image
    };
    if tr.cvars.r_nobind.integer() != 0 && tr.tr.dlight_image < tr.tr.images.len() {
        // performance evaluation option
        image = tr.tr.dlight_image;
    }
    let frame_count = tr.tr.frame_count;
    let Some(img) = tr.tr.images.get_mut(image) else {
        return TexBinding { image, sampler: SamplerKey::default() };
    };
    img.frame_used = frame_count;
    TexBinding { image, sampler: SamplerKey::for_image(img.wrap_clamp_mode, img.mipmap, frame.texture_mode, frame.anisotropy) }
}

/// `GL_Bind` of a possibly NULL image.
fn bind_opt(tr: &mut TrRenderer, frame: &Frame, image: Option<ImageIndex>) -> TexBinding {
    match image {
        Some(i) => bind(tr, frame, i),
        None => {
            com_printf!("WARNING: GL_Bind: NULL image\n");
            bind(tr, frame, tr.tr.default_image)
        }
    }
}

/// `R_BindAnimatedImage`: the image of bundle `unit` of stage `stage` of
/// `tess.shader` for `tess.shaderTime`.
///
/// ioq3 fix: the frame index is computed in 64 bits and wrapped without a
/// negative modulus. `videoMap` bundles bind their scratch image
/// (`image[0]`), which `RE_UploadCinematic` fills.
fn bind_animated_image(tr: &mut TrRenderer, frame: &Frame, stage: usize, unit: usize) -> TexBinding {
    let bundle = &tr.tr.shaders[tr.tess.shader].stages[stage].bundle[unit];
    if bundle.is_video_map || bundle.num_image_animations <= 1 {
        let image = bundle.image[0];
        return bind_opt(tr, frame, image);
    }

    // it is necessary to do this messy calc to make sure animations line up
    // exactly with waveforms of the same frequency
    let mut index = (tr.tess.shader_time * bundle.image_animation_speed as f64 * FUNCTABLE_SIZE as f64) as i64;
    index >>= FUNCTABLE_SIZE2;
    if index < 0 {
        index = 0; // may happen with shader time offsets
    }
    let n = bundle.num_image_animations.min(bundle.image.len()) as i64;
    index %= n;
    let image = bundle.image[index as usize];
    bind_opt(tr, frame, image)
}

/// `GL_State`'s ERR_DROP for invalid blend bits.
fn check_state(state_bits: u32) -> Q3Result<()> {
    if let Err(e) = validate_blend_bits(state_bits) {
        drop_error!("{e}");
    }
    Ok(())
}

/// The pipeline of a draw: `GL_State( state_bits )`, `GL_Cull( cull )`
/// (with the view's mirror flip), the polygon offset, the env of unit 1
/// and the portal clip plane of the current view.
fn key(tr: &TrRenderer, frame: &Frame, state_bits: u32, cull: CullType, polygon_offset: bool, tex_env: TexEnv) -> PipelineKey {
    PipelineKey::new(state_bits, cull, tr.back_end.view_parms.is_mirror, polygon_offset, tex_env, frame.clip_plane, frame.targets)
}

/// `glDrawElements( tess.indexes )`: the batch's indexes in the frame,
/// recorded on first use.
fn batch_indices(tr: &TrRenderer, frame: &mut Frame) -> (u32, u32) {
    if let Some(b) = frame.batch_indices {
        return b;
    }
    let n = tr.tess.num_indexes.min(SHADER_MAX_INDEXES);
    let b = frame.push_indices(&tr.tess.indexes[..n]);
    frame.batch_indices = Some(b);
    b
}

/// The batch's vertexes with the stage's texture coordinates and colours.
fn push_stage_vertices(tr: &TrRenderer, frame: &mut Frame, src: Source) -> i32 {
    let t = &*tr.tess;
    let n = t.num_vertexes;
    let pos = |i: usize| [t.xyz[i][0], t.xyz[i][1], t.xyz[i][2]];
    match src {
        Source::Svars => frame.push_vertices((0..n).map(|i| StageVertex {
            position: pos(i),
            tc0: t.svars.texcoords[0][i],
            tc1: t.svars.texcoords[1][i],
            color: t.svars.colors[i],
        })),
        Source::TessTexCoordsSvarsColors => frame.push_vertices((0..n).map(|i| StageVertex {
            position: pos(i),
            tc0: t.tex_coords[i][0],
            tc1: t.tex_coords[i][1],
            color: t.svars.colors[i],
        })),
        Source::TessTexCoordsWhite => frame.push_vertices((0..n).map(|i| StageVertex {
            position: pos(i),
            tc0: t.tex_coords[i][0],
            tc1: t.tex_coords[i][1],
            color: t.constant_color255[i],
        })),
    }
}

/// `tess.dlightBits && tess.shader->sort <= SS_OPAQUE`.
fn tess_needs_dlights(tr: &TrRenderer) -> bool {
    tr.tess.dlight_bits != 0 && tr.tr.shaders[tr.tess.shader].sort <= sort::SS_OPAQUE
}

/// `tess.fogNum && tess.shader->fogPass`.
fn tess_needs_fog_pass(tr: &TrRenderer) -> bool {
    tr.tess.fog_num != 0 && tr.tr.shaders[tr.tess.shader].fog_pass != FogPass::None
}

/// The packed fog color of `tess.fog_num` (`fog->colorInt`).
fn tess_fog_color(tr: &TrRenderer) -> [u8; 4] {
    tr.tr.world.as_deref().and_then(|w| w.fogs.get(tr.tess.fog_num as usize)).map(|f| f.color_int.to_le_bytes()).unwrap_or([0; 4])
}

impl WgpuTessSink {
    /// A sink recording into `frame`.
    pub fn new(frame: Rc<RefCell<Frame>>) -> WgpuTessSink {
        WgpuTessSink { frame, dlight_tex_coords: Vec::new(), dlight_colors: Vec::new(), dlight_clip_bits: Vec::new(), dlight_hit_indexes: Vec::new() }
    }

    /// `RB_IterateStagesGeneric`.
    fn iterate_stages_generic(&mut self, tr: &mut TrRenderer, frame: &mut Frame, polygon_offset: bool) -> Q3Result<()> {
        let sh = &tr.tr.shaders[tr.tess.shader];
        let (num_stages, cull, multitexture_env) = (sh.stages.len(), sh.cull_type, sh.multitexture_env);
        for stage in 0..num_stages {
            tr.compute_colors(stage);
            tr.compute_tex_coords(stage);

            let st = &tr.tr.shaders[tr.tess.shader].stages[stage];
            let multi = st.bundle[1].image[0].is_some();
            let vertex_lightmap = st.bundle[0].vertex_lightmap;
            let is_lightmap = st.bundle[0].is_lightmap || st.bundle[1].is_lightmap;
            let state_bits = st.state_bits;
            check_state(state_bits)?;
            let r_lightmap = tr.cvars.r_lightmap.integer() != 0;

            let base = push_stage_vertices(tr, frame, Source::Svars);
            let indices = batch_indices(tr, frame);
            if multi {
                // DrawMultitextured
                let env = if r_lightmap { GL_REPLACE } else { multitexture_env };
                let Some(tex_env) = TexEnv::from_gl(env) else {
                    drop_error!("GL_TexEnv: invalid env '{env}' passed");
                };
                let t0 = bind_animated_image(tr, frame, stage, 0);
                let t1 = bind_animated_image(tr, frame, stage, 1);
                let k = key(tr, frame, state_bits, cull, polygon_offset, tex_env);
                frame.draw(k, t0, Some(t1), indices, base);
            } else {
                let cv = &tr.cvars;
                let t0 = if vertex_lightmap
                    && ((cv.r_vertex_light.integer() != 0 && cv.r_ui_full_screen.integer() == 0) || tr.gl_config.hardware_type == GLHW_PERMEDIA2)
                    && r_lightmap
                {
                    bind(tr, frame, tr.tr.white_image)
                } else {
                    bind_animated_image(tr, frame, stage, 0)
                };
                let k = key(tr, frame, state_bits, cull, polygon_offset, TexEnv::None);
                frame.draw(k, t0, None, indices, base);
            }
            // allow skipping out to show just lightmaps during development
            if r_lightmap && (is_lightmap || vertex_lightmap) {
                break;
            }
        }
        Ok(())
    }

    /// `ProjectDlightTexture`: dynamic lighting with another rendering
    /// pass, additive with `tr.dlightImage` over the triangles the light
    /// reaches.
    ///
    /// ioq3 fix: with `r_dlightBacks 0`, vertexes facing away from the
    /// light are fully clipped (the default 1 behaves as retail).
    fn project_dlight_texture(&mut self, tr: &mut TrRenderer, frame: &mut Frame, polygon_offset: bool) -> Q3Result<()> {
        let num_dlights = tr.back_end.refdef.num_dlights;
        if num_dlights == 0 {
            return Ok(());
        }
        let nv = tr.tess.num_vertexes;
        self.dlight_tex_coords.resize(nv.max(self.dlight_tex_coords.len()), [0.0; 2]);
        self.dlight_colors.resize(nv.max(self.dlight_colors.len()), [0; 4]);
        self.dlight_clip_bits.resize(nv.max(self.dlight_clip_bits.len()), 0);
        let dlight_backs = tr.cvars.r_dlight_backs.integer() != 0;
        let cull = tr.tr.shaders[tr.tess.shader].cull_type;

        for l in 0..num_dlights {
            if tr.tess.dlight_bits & (1 << l) == 0 {
                continue; // this surface definitely doesn't have any of this light
            }
            let Some(&dl) = tr.back_end_data.dlights.get(tr.back_end.refdef.first_dlight + l) else { break };
            let origin = dl.transformed;
            let radius = dl.radius;
            let scale = 1.0f32 / radius;
            let float_color = [dl.color[0] * 255.0, dl.color[1] * 255.0, dl.color[2] * 255.0];

            for i in 0..nv {
                let xyz = tr.tess.xyz[i];
                let mut dist = origin - Vec3::new(xyz[0], xyz[1], xyz[2]);
                let mut clip = 0u8;
                let modulate;

                tr.back_end.pc.c_dlight_vertexes += 1;

                let tc = &mut self.dlight_tex_coords[i];
                tc[0] = 0.5f32 + dist[0] * scale;
                tc[1] = 0.5f32 + dist[1] * scale;

                let n = tr.tess.normal[i];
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
                        modulate = if dist[2] < radius * 0.5f32 { 1.0 } else { 2.0f32 * (radius - dist[2]) * scale };
                    }
                }
                self.dlight_clip_bits[i] = clip;
                self.dlight_colors[i] = [
                    (float_color[0] * modulate) as i32 as u8,
                    (float_color[1] * modulate) as i32 as u8,
                    (float_color[2] * modulate) as i32 as u8,
                    255,
                ];
            }

            // build a list of triangles that need light
            self.dlight_hit_indexes.clear();
            let ni = tr.tess.num_indexes.min(SHADER_MAX_INDEXES);
            let bits = |x: u32| self.dlight_clip_bits.get(x as usize).copied().unwrap_or(63);
            for tri in tr.tess.indexes[..ni].chunks_exact(3) {
                if bits(tri[0]) & bits(tri[1]) & bits(tri[2]) != 0 {
                    continue; // not lighted
                }
                self.dlight_hit_indexes.extend_from_slice(tri);
            }
            if self.dlight_hit_indexes.is_empty() {
                continue;
            }

            let t = &*tr.tess;
            let (tcs, colors) = (&self.dlight_tex_coords, &self.dlight_colors);
            let base = frame.push_vertices((0..nv).map(|i| StageVertex {
                position: [t.xyz[i][0], t.xyz[i][1], t.xyz[i][2]],
                tc0: tcs[i],
                tc1: [0.0; 2],
                color: colors[i],
            }));
            let indices = frame.push_indices(&self.dlight_hit_indexes);
            let t0 = bind(tr, frame, tr.tr.dlight_image);
            // include GLS_DEPTHFUNC_EQUAL so alpha tested surfaces don't add light
            // where they aren't rendered
            let bits = if dl.additive {
                GLS_SRCBLEND_ONE | GLS_DSTBLEND_ONE | GLS_DEPTHFUNC_EQUAL
            } else {
                GLS_SRCBLEND_DST_COLOR | GLS_DSTBLEND_ONE | GLS_DEPTHFUNC_EQUAL
            };
            let k = key(tr, frame, bits, cull, polygon_offset, TexEnv::None);
            frame.draw(k, t0, None, indices, base);
            let n = self.dlight_hit_indexes.len() as i32;
            tr.back_end.pc.c_total_indexes += n;
            tr.back_end.pc.c_dlight_indexes += n;
        }
        Ok(())
    }

    /// `RB_FogPass`: blends a fog texture on top of everything else.
    fn fog_pass(&mut self, tr: &mut TrRenderer, frame: &mut Frame, polygon_offset: bool) {
        let color = tess_fog_color(tr);
        let n = tr.tess.num_vertexes;
        tr.tess.svars.colors[..n].fill(color);
        tr.rb_calc_fog_tex_coords(0);

        let t0 = bind(tr, frame, tr.tr.fog_image);
        let sh = &tr.tr.shaders[tr.tess.shader];
        let bits = if sh.fog_pass == FogPass::Equal {
            GLS_SRCBLEND_SRC_ALPHA | GLS_DSTBLEND_ONE_MINUS_SRC_ALPHA | GLS_DEPTHFUNC_EQUAL
        } else {
            GLS_SRCBLEND_SRC_ALPHA | GLS_DSTBLEND_ONE_MINUS_SRC_ALPHA
        };
        let k = key(tr, frame, bits, sh.cull_type, polygon_offset, TexEnv::None);
        let base = push_stage_vertices(tr, frame, Source::Svars);
        let indices = batch_indices(tr, frame);
        frame.draw(k, t0, None, indices, base);
    }

    /// The dynamic lights and the fog after a batch's stages.
    fn dlights_and_fog(&mut self, tr: &mut TrRenderer, frame: &mut Frame, polygon_offset: bool, check_surface_flags: bool) -> Q3Result<()> {
        // now do any dynamic lighting needed
        let flags_ok = !check_surface_flags || tr.tr.shaders[tr.tess.shader].surface_flags & (SURF_NODLIGHT | SURF_SKY) == 0;
        if tess_needs_dlights(tr) && flags_ok {
            self.project_dlight_texture(tr, frame, polygon_offset)?;
        }
        // now do fog
        if tess_needs_fog_pass(tr) {
            self.fog_pass(tr, frame, polygon_offset);
        }
        Ok(())
    }

    /// `RB_StageIteratorGeneric`.
    fn stage_iterator_generic(&mut self, tr: &mut TrRenderer, frame: &mut Frame) -> Q3Result<()> {
        tr.rb_deform_tess_geometry();
        let polygon_offset = tr.tr.shaders[tr.tess.shader].polygon_offset;
        self.iterate_stages_generic(tr, frame, polygon_offset)?;
        self.dlights_and_fog(tr, frame, polygon_offset, true)
    }

    /// `RB_StageIteratorVertexLitTexture`.
    fn stage_iterator_vertex_lit_texture(&mut self, tr: &mut TrRenderer, frame: &mut Frame) -> Q3Result<()> {
        // compute colors
        tr.rb_calc_diffuse_color();
        let sh = &tr.tr.shaders[tr.tess.shader];
        let (cull, state_bits) = (sh.cull_type, sh.stages.first().map_or(GLS_DEFAULT, |s| s.state_bits));
        check_state(state_bits)?;
        let t0 = bind_animated_image(tr, frame, 0, 0);
        let k = key(tr, frame, state_bits, cull, false, TexEnv::None);
        let base = push_stage_vertices(tr, frame, Source::TessTexCoordsSvarsColors);
        let indices = batch_indices(tr, frame);
        frame.draw(k, t0, None, indices, base);
        self.dlights_and_fog(tr, frame, false, false)
    }

    /// `RB_StageIteratorLightmappedMultitexture`.
    fn stage_iterator_lightmapped_multitexture(&mut self, tr: &mut TrRenderer, frame: &mut Frame) -> Q3Result<()> {
        let cull = tr.tr.shaders[tr.tess.shader].cull_type;
        let tex_env = if tr.cvars.r_lightmap.integer() != 0 { TexEnv::Replace } else { TexEnv::Modulate };
        let t0 = bind_animated_image(tr, frame, 0, 0);
        let t1 = bind_animated_image(tr, frame, 0, 1);
        let k = key(tr, frame, GLS_DEFAULT, cull, false, tex_env);
        let base = push_stage_vertices(tr, frame, Source::TessTexCoordsWhite);
        let indices = batch_indices(tr, frame);
        frame.draw(k, t0, Some(t1), indices, base);
        self.dlights_and_fog(tr, frame, false, false)
    }

    /// `RB_StageIteratorSky`.
    ///
    /// TODO(sky): not drawn yet. The GL port (`tr_sky.rs`,
    /// `rb_stage_iterator_sky`) clips the sky polygons on the CPU
    /// (`clip_sky_polygons`), draws the outer box at depth range 1..1
    /// (`frame.set_depth_range(1.0, 1.0)`) with the view origin added to
    /// the world modelview, builds the cloud layers into `tess`
    /// (`r_build_cloud_data`) and runs the generic iterator on them
    /// ([`WgpuTessSink::stage_iterator_generic`]), then sets
    /// `back_end.sky_rendered_this_view`. The box needs `draw_sky_box`'s
    /// vertexes split from its GL calls. `r_fastsky` draws nothing here
    /// (the view was cleared to black by `RB_BeginDrawingView`).
    fn stage_iterator_sky(&mut self, _tr: &mut TrRenderer, _frame: &mut Frame) -> Q3Result<()> {
        Ok(())
    }

    /// `DrawTris` (`r_showtris`): the batch's triangle outlines in white,
    /// never occluded (depth range 0..0).
    fn draw_tris(&mut self, tr: &mut TrRenderer, frame: &mut Frame) {
        let t0 = bind(tr, frame, tr.tr.white_image);
        let cull = tr.tr.shaders[tr.tess.shader].cull_type;
        let k = key(tr, frame, GLS_POLYMODE_LINE | GLS_DEPTHMASK_TRUE, cull, false, TexEnv::None);
        let t = &*tr.tess;
        let base = frame.push_vertices(
            (0..t.num_vertexes).map(|i| StageVertex { position: [t.xyz[i][0], t.xyz[i][1], t.xyz[i][2]], tc0: [0.0; 2], tc1: [0.0; 2], color: [255; 4] }),
        );
        let indices = batch_indices(tr, frame);
        let v = frame.viewport_value();
        frame.set_depth_range(0.0, 0.0);
        frame.draw(k, t0, None, indices, base);
        frame.set_depth_range(v.min_depth, v.max_depth);
    }
}

impl TessSink for WgpuTessSink {
    /// `RB_EndSurface` from the call of the stage iterator on (the checks
    /// and counters are done by the front end).
    fn flush(&mut self, tr: &mut TrRenderer) -> Q3Result<()> {
        if tr.tess.shader == tr.tr.shadow_shader {
            // TODO(shadows): RB_ShadowTessEnd (r_shadows 2), the stencil
            // volumes of tr_shadows.rs; RB_ShadowFinish goes at the hook in
            // WgpuBackend::render_draw_surf_list.
            return Ok(());
        }
        let frame = self.frame.clone();
        let mut frame = frame.borrow_mut();
        frame.batch_indices = None;
        let r = match tr.tess.current_stage_iterator {
            StageIterator::Generic => self.stage_iterator_generic(tr, &mut frame),
            StageIterator::Sky => self.stage_iterator_sky(tr, &mut frame),
            StageIterator::VertexLitTexture => self.stage_iterator_vertex_lit_texture(tr, &mut frame),
            StageIterator::LightmappedMultitexture => self.stage_iterator_lightmapped_multitexture(tr, &mut frame),
        };
        // draw debugging stuff (r_shownormals is not drawn)
        if r.is_ok() && tr.cvars.r_showtris.integer() != 0 && tr.tess.current_stage_iterator != StageIterator::Sky {
            self.draw_tris(tr, &mut frame);
        }
        frame.batch_indices = None;
        r
    }
}
