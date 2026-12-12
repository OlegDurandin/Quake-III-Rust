//! Light flares: visibility tests by reading back depth, fading, drawing.
//! Port of `tr_flares.c`. Group E.
//!
//! A surface flagged as flaring records the depth its midpoint should have
//! when it is tessellated (`RB_AddFlare`). After the opaque surfaces of a
//! view are drawn, the depth buffer is read back at each flare; if the
//! point isn't hidden the flare is drawn. The intensity fades up and down
//! over several frames to avoid popping, which is the only scene-to-scene
//! state of the renderer. `RB_RenderFlares` runs once per view.

use q3_common::error::Q3Result;
use q3_shared::math::Vec3;

use crate::qgl::{GL_CLIP_PLANE0, GL_DEPTH_COMPONENT, GL_FLOAT, GL_MODELVIEW, GL_PROJECTION};
use crate::tr_main::{r_transform_clip_to_window, r_transform_model_to_clip};
use crate::{EntityRef, TrRenderer};

/// `MAX_FLARES`.
pub const MAX_FLARES: usize = 128;
/// `FLARE_STDCOEFF`.
pub const FLARE_STDCOEFF: &str = "150";

/// What a flare belongs to (C: the `void *surface` identity pointer).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FlareKey {
    /// A world flare surface (index into `tr.world.surfaces`).
    #[default]
    None,
    Surface(u32),
    /// A dlight (`RB_AddDlightFlares`), by index in the refdef's dlights.
    Dlight(u32),
}

/// `flare_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Flare {
    pub surface: FlareKey,
    /// For recursive portals.
    pub frame_scene_num: i32,
    pub fog_num: i32,
    pub added_frame: i32,
    pub in_portal: bool,
    pub visible: bool,
    pub draws_since_last: i32,
    pub fade_time: i32,
    pub eye_z: f32,
    pub window_x: i32,
    pub window_y: i32,
    pub draw_intensity: f32,
    pub origin: Vec3,
    pub color: Vec3,
}

/// The statics of tr_flares.c (C: a fixed pool of `MAX_FLARES` with
/// active / inactive linked lists).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FlareModState {
    pub flares: Vec<Flare>,
    /// Active flares, most recently added first (`r_activeFlares`).
    pub active: Vec<usize>,
    /// Free pool entries (`r_inactiveFlares`); the head of the C list is
    /// the last element.
    pub inactive: Vec<usize>,
}

impl TrRenderer {
    /// `R_ClearFlares`.
    pub fn r_clear_flares(&mut self) {
        let f = &mut self.flares;
        f.flares = vec![Flare::default(); MAX_FLARES];
        f.active.clear();
        // C pushes 0..MAX_FLARES onto the inactive list: the head is the last
        f.inactive = (0..MAX_FLARES).collect();
    }

    /// `RB_AddFlare`: projects `point` and records the flare for this view
    /// if it is on screen. Called at surface tessellation time.
    ///
    /// ioq3 fix: a flare whose `normal` faces away from the viewer is not
    /// added (1.32 scales its color by the negative dot product, which
    /// wraps when converted to bytes). The point is kept in `origin`.
    pub fn rb_add_flare(
        &mut self,
        surface: FlareKey,
        fog_num: i32,
        point: Vec3,
        color: Vec3,
        normal: Option<Vec3>,
    ) {
        self.back_end.pc.c_flare_adds += 1;

        // fade the intensity of the flare down as the
        // light surface turns away from the viewer
        let mut d = None;
        if let Some(normal) = normal {
            let mut local = self.back_end.view_parms.ori.origin - point;
            local.normalize_fast();
            let dot = local.dot(normal);
            // if the viewer is behind the flare don't add it
            if dot < 0.0 {
                return;
            }
            d = Some(dot);
        }

        // if the point is off the screen, don't bother adding it
        // calculate screen coordinates and depth
        let vp = self.back_end.view_parms;
        let (eye, clip) = r_transform_model_to_clip(
            point,
            &self.back_end.ori.model_matrix,
            &vp.projection_matrix,
        );

        // check to see if the point is completely off screen
        for i in 0..3 {
            if clip[i] >= clip[3] || clip[i] <= -clip[3] {
                return;
            }
        }

        let (_normalized, window) = r_transform_clip_to_window(&clip, &vp);

        if window[0] < 0.0
            || window[0] >= vp.viewport_width as f32
            || window[1] < 0.0
            || window[1] >= vp.viewport_height as f32
        {
            return; // shouldn't happen, since we check the clip[] above, except for FP rounding
        }

        // see if a flare with a matching surface, scene, and view exists
        let st = &mut self.flares;
        let found = st.active.iter().copied().find(|&i| {
            let f = &st.flares[i];
            f.surface == surface
                && f.frame_scene_num == vp.frame_scene_num
                && f.in_portal == vp.is_portal
        });

        // allocate a new one
        let fi = match found {
            Some(fi) => fi,
            None => {
                let Some(fi) = st.inactive.pop() else {
                    // the list is completely full
                    return;
                };
                st.active.insert(0, fi);
                let f = &mut st.flares[fi];
                f.surface = surface;
                f.frame_scene_num = vp.frame_scene_num;
                f.in_portal = vp.is_portal;
                f.added_frame = -1;
                fi
            }
        };

        let time = self.back_end.refdef.time;
        let f = &mut st.flares[fi];
        if f.added_frame != vp.frame_count - 1 {
            f.visible = false;
            f.fade_time = time - 2000;
        }

        f.added_frame = vp.frame_count;
        f.fog_num = fog_num;
        f.origin = point;

        f.color = color;
        if let Some(d) = d {
            f.color = f.color.scale(d);
        }

        // save info needed to test
        f.window_x = vp.viewport_x + window[0] as i32;
        f.window_y = vp.viewport_y + window[1] as i32;

        f.eye_z = eye[2];
    }

    /// `RB_AddDlightFlares`.
    ///
    /// ioq3 fix: works without a world (fog 0).
    pub fn rb_add_dlight_flares(&mut self) {
        if self.cvars.r_flares.integer() == 0 {
            return;
        }

        let rd = self.back_end.refdef;
        for i in 0..rd.num_dlights {
            let l = self.back_end_data.dlights[rd.first_dlight + i];

            // find which fog volume the light is in
            let mut fog_num = 0;
            if let Some(world) = self.tr.world.as_deref() {
                for (j, fog) in world.fogs.iter().enumerate().skip(1) {
                    if (0..3)
                        .all(|k| l.origin[k] >= fog.bounds[0][k] && l.origin[k] <= fog.bounds[1][k])
                    {
                        fog_num = j as i32;
                        break;
                    }
                }
            }

            self.rb_add_flare(FlareKey::Dlight(i as u32), fog_num, l.origin, l.color, None);
        }
    }

    /// `RB_TestFlare`: reads back the depth at the flare and fades it in or
    /// out.
    fn rb_test_flare(&mut self, fi: usize) {
        self.back_end.pc.c_flare_tests += 1;

        // doing a readpixels is as good as doing a glFinish(), so
        // don't bother with another sync
        self.gl_state.finish_called = false;

        // read back the z buffer contents (r_fbo: from a buffer that can be
        // read)
        self.window.prepare_read();
        let (x, y) = (
            self.flares.flares[fi].window_x,
            self.flares.flares[fi].window_y,
        );
        let mut depth = 0.0f32;
        let gl = self.gl();
        // SAFETY: back end; the context is current and `depth` holds the
        // one float read.
        unsafe {
            gl.read_pixels(
                x,
                y,
                1,
                1,
                GL_DEPTH_COMPONENT,
                GL_FLOAT,
                (&mut depth as *mut f32).cast(),
            );
        }

        let pm = &self.back_end.view_parms.projection_matrix;
        let screen_z = pm[14] / ((2.0 * depth - 1.0) * pm[11] - pm[10]);

        let time = self.back_end.refdef.time;
        let flare_fade = self.cvars.r_flare_fade.value();
        let f = &mut self.flares.flares[fi];
        let visible = (-f.eye_z - -screen_z) < 24.0;

        let mut fade = if visible {
            if !f.visible {
                f.visible = true;
                f.fade_time = time - 1;
            }
            ((time - f.fade_time) as f32 / 1000.0f32) * flare_fade
        } else {
            if f.visible {
                f.visible = false;
                f.fade_time = time - 1;
            }
            1.0f32 - ((time - f.fade_time) as f32 / 1000.0f32) * flare_fade
        };

        fade = fade.clamp(0.0, 1.0);

        f.draw_intensity = fade;
    }

    /// `RB_RenderFlare`: a screen space quad with the flare shader.
    ///
    /// ioq3 fix: the distance used for the size is at least 1 (1.32
    /// divides by `-eyeZ`, which can be ~0). The quad's z is 0 (C leaves
    /// whatever the tessellator held).
    fn rb_render_flare(&mut self, fi: usize) -> Q3Result<()> {
        self.back_end.pc.c_flare_renders += 1;

        let f = self.flares.flares[fi];
        let color = f.color.scale(f.draw_intensity * self.tr.identity_light);
        let icolor = [
            (color[0] * 255.0) as i32 as u8,
            (color[1] * 255.0) as i32 as u8,
            (color[2] * 255.0) as i32 as u8,
            255,
        ];

        // we don't want too big values anyways when dividing by distance
        let distance = if f.eye_z > -1.0f32 { 1.0f32 } else { -f.eye_z };
        let size = self.back_end.view_parms.viewport_width as f32
            * (self.cvars.r_flare_size.value() / 640.0f32 + 8.0 / distance);

        self.rb_begin_surface(self.tr.flare_shader, f.fog_num);

        // FIXME: use quadstamp?
        let (wx, wy) = (f.window_x as f32, f.window_y as f32);
        let corners = [
            ([wx - size, wy - size], [0.0, 0.0]),
            ([wx - size, wy + size], [0.0, 1.0]),
            ([wx + size, wy + size], [1.0, 1.0]),
            ([wx + size, wy - size], [1.0, 0.0]),
        ];
        let tess = &mut *self.tess;
        for (xy, st) in corners {
            let n = tess.num_vertexes;
            tess.xyz[n] = [xy[0], xy[1], 0.0, tess.xyz[n][3]];
            tess.tex_coords[n][0] = st;
            tess.vertex_colors[n] = icolor;
            tess.num_vertexes += 1;
        }

        let ni = tess.num_indexes;
        tess.indexes[ni..ni + 6].copy_from_slice(&[0, 1, 2, 0, 2, 3]);
        tess.num_indexes += 6;

        self.rb_end_surface()
    }

    /// `RB_RenderFlares`: tests visibility (reads depth) and draws the
    /// active flares.
    ///
    /// Because flares simulate an ocular effect they should be drawn after
    /// all views of the frame, but portals use the depth buffer to mark off
    /// areas, so they are drawn after each view: flares in mirrors or
    /// portals don't dim properly when occluded by something in the main
    /// view, and portal flares that should extend past the portal edge are
    /// overwritten.
    ///
    /// ioq3 fix: the current entity is reset to the world (with the view's
    /// world orientation) so the last entity's flags don't affect the
    /// flares.
    pub fn rb_render_flares(&mut self) -> Q3Result<()> {
        if self.cvars.r_flares.integer() == 0 {
            return Ok(());
        }

        // Reset currentEntity to world so that any previously referenced entities
        // don't have influence on the rendering of these flares (i.e. RF_ renderer flags).
        self.back_end.current_entity = EntityRef::World;
        self.back_end.ori = self.back_end.view_parms.world;

        // perform z buffer readback on each flare in this view
        let vp = self.back_end.view_parms;
        let mut draw = false;
        let active = std::mem::take(&mut self.flares.active);
        let mut kept = Vec::with_capacity(active.len());
        for fi in active {
            let f = self.flares.flares[fi];
            // throw out any flares that weren't added last frame
            if f.added_frame < vp.frame_count - 1 {
                self.flares.inactive.push(fi);
                continue;
            }

            // don't draw any here that aren't from this scene / portal
            self.flares.flares[fi].draw_intensity = 0.0;
            if f.frame_scene_num == vp.frame_scene_num && f.in_portal == vp.is_portal {
                self.rb_test_flare(fi);
                if self.flares.flares[fi].draw_intensity != 0.0 {
                    draw = true;
                } else {
                    // this flare has completely faded out, so remove it from the chain
                    self.flares.inactive.push(fi);
                    continue;
                }
            }

            kept.push(fi);
        }
        self.flares.active = kept;

        if !draw {
            return Ok(()); // none visible
        }

        let gl = self.gl();
        // SAFETY: back end; the context is current.
        unsafe {
            if vp.is_portal {
                gl.disable(GL_CLIP_PLANE0);
            }

            gl.push_matrix();
            gl.load_identity();
            gl.matrix_mode(GL_PROJECTION);
            gl.push_matrix();
            gl.load_identity();
            gl.ortho(
                vp.viewport_x as f64,
                (vp.viewport_x + vp.viewport_width) as f64,
                vp.viewport_y as f64,
                (vp.viewport_y + vp.viewport_height) as f64,
                -99999.0,
                99999.0,
            );
        }

        let mut result = Ok(());
        for fi in self.flares.active.clone() {
            let f = &self.flares.flares[fi];
            if f.frame_scene_num == vp.frame_scene_num
                && f.in_portal == vp.is_portal
                && f.draw_intensity != 0.0
            {
                result = self.rb_render_flare(fi);
                if result.is_err() {
                    break;
                }
            }
        }

        // SAFETY: as above.
        unsafe {
            gl.pop_matrix();
            gl.matrix_mode(GL_MODELVIEW);
            gl.pop_matrix();
        }
        result
    }
}
