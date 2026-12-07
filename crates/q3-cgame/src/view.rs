//! Setup all the parameters (position, angle, etc) for a 3D rendering
//! (port of `code/cgame/cg_view.c`).

use q3_common::error::Q3Result;
use q3_shared::tr_types::StereoFrame;

use crate::CgameImport;
use crate::local::*;

impl Cg {
    /// `CG_AddBufferedSound`.
    pub fn add_buffered_sound(&mut self, sfx: i32) {
        if sfx == 0 {
            return;
        }
        let next = (self.cg.sound_buffer_in + 1) % MAX_SOUNDBUFFER as i32;
        if next == self.cg.sound_buffer_out {
            self.cg.sound_buffer_out = (self.cg.sound_buffer_out + 1) % MAX_SOUNDBUFFER as i32;
        }
        self.cg.sound_buffer[self.cg.sound_buffer_in as usize] = sfx;
        self.cg.sound_buffer_in = next;
    }

    /// `CG_ZoomDown_f`.
    pub fn zoom_down_f(&mut self) {
        if !self.cg.zoomed {
            self.cg.zoomed = true;
            self.cg.zoom_time = self.cg.time;
        }
    }

    /// `CG_ZoomUp_f`.
    pub fn zoom_up_f(&mut self) {
        if self.cg.zoomed {
            self.cg.zoomed = false;
            self.cg.zoom_time = self.cg.time;
        }
    }

    /// `CG_DrawActiveFrame`: generates and draws a game scene and status
    /// information at the given time.
    /// ioq3 fix: keep spectators in first person when following a dead player.
    pub fn cg_draw_active_frame(
        &mut self,
        imp: &mut dyn CgameImport,
        server_time: i32,
        stereo_view: StereoFrame,
        demo_playback: bool,
    ) -> Q3Result<()> {
        self.cg.time = server_time;
        self.cg.demo_playback = demo_playback;
        self.update_cvars(imp)?;
        if !self.cg.info_screen_text.is_empty() {
            return self.draw_information(imp);
        }
        imp.s_clear_looping_sounds(false);
        imp.r_clear_scene();
        self.process_snapshots(imp)?;
        let Some(slot) = self.cg.snap else {
            return self.draw_information(imp);
        };
        if self.snap().snap_flags & q3_common::protocol::SNAPFLAG_NOT_ACTIVE != 0 {
            return self.draw_information(imp);
        }
        imp.set_user_cmd_value(self.cg.weapon_select, self.cg.zoom_sensitivity);
        self.cg.client_frame += 1;
        self.predict_player_state(imp)?;
        let ps = self.cg.predicted_player_state;
        self.cg.rendering_third_person = self.snap().ps.persistant[q3_bg::PERS_TEAM]
            != q3_bg::TEAM_SPECTATOR
            && (self.cv.cg_third_person.integer != 0
                || self.snap().ps.stats[q3_bg::STAT_HEALTH] <= 0);
        let in_water = self.calc_view_values(imp)?;
        let origin = self.cg.refdef.vieworg;
        let axis = self.cg.refdef.viewaxis;
        if !self.cg.rendering_third_person {
            self.damage_blend_blob(imp)?;
        }
        if !self.cg.hyperspace {
            self.add_packet_entities(imp)?;
            self.add_marks(imp)?;
            self.add_particles(imp)?;
            self.add_local_entities(imp)?;
        }
        if !self.cg.rendering_third_person && !self.cg.test_gun {
            self.add_view_weapon(imp, &ps)?;
        }
        self.play_buffered_sounds(imp)?;
        if self.cg.test_model_entity.h_model != 0 {
            self.add_test_model(imp)?;
        }
        self.cg.refdef.areamask = self.cg.active_snapshots[slot].areamask;
        self.cg.refdef.time = self.cg.time;
        self.powerup_timer_sounds(imp)?;
        imp.s_respatialize(self.snap().ps.client_num, origin, axis, i32::from(in_water));
        if stereo_view != StereoFrame::Right {
            self.cg.frametime = (self.cg.time - self.cg.old_time).max(0);
            self.cg.old_time = self.cg.time;
            self.add_lagometer_frame_info();
        }
        let fade = self.cv.cg_timescale_fade_speed.value;
        let target = self.cv.cg_timescale_fade_end.value;
        let scale = self.cv.cg_timescale.value;
        if scale != target && fade > 0. {
            let step = fade * self.cg.frametime as f32 * 0.001;
            let next = if scale < target {
                (scale + step).min(target)
            } else {
                (scale - step).max(target)
            };
            imp.cvar_set("timescale", &next.to_string());
        }
        if self.cv.cg_stats.integer != 0 {
            imp.print(&format!("cg.clientFrame:{}\n", self.cg.client_frame));
        }
        self.draw_active(imp, stereo_view)
    }
}

impl Cg {
    /// `CG_CalcVrect`.
    fn calc_vrect(&mut self, imp: &mut dyn CgameImport) {
        let size = if self.snap().ps.pm_type == q3_bg::PM_INTERMISSION {
            100
        } else {
            let size = self.cv.cg_viewsize.integer.clamp(30, 100);
            if size != self.cv.cg_viewsize.integer {
                imp.cvar_set("cg_viewsize", &size.to_string());
            }
            size
        };
        let rd = &mut self.cg.refdef;
        let gl = &self.cgs.glconfig;
        rd.width = (gl.vid_width * size / 100) & !1;
        rd.height = (gl.vid_height * size / 100) & !1;
        rd.x = (gl.vid_width - rd.width) / 2;
        rd.y = (gl.vid_height - rd.height) / 2;
    }
    /// `CG_CalcFov`.
    fn calc_fov(&mut self, imp: &mut dyn CgameImport) -> Q3Result<bool> {
        let mut x = 90.;
        if self.cg.predicted_player_state.pm_type != q3_bg::PM_INTERMISSION {
            if self.cgs.dmflags & q3_bg::DF_FIXED_FOV == 0 {
                x = self.cv.cg_fov.value.clamp(1., 160.);
            }
            let zoom = self.cv.cg_zoom_fov.value.clamp(1., 160.);
            let f = (self.cg.time - self.cg.zoom_time) as f32 / ZOOM_TIME as f32;
            if self.cg.zoomed {
                x = if f > 1. { zoom } else { x + f * (zoom - x) };
            } else if f <= 1. {
                x = zoom + f * (x - zoom);
            }
        }
        let rd = &self.cg.refdef;
        let focal = (rd.width as f64 / ((x / 360.) as f64 * std::f64::consts::PI).tan()) as f32;
        let radians = (rd.height as f64).atan2(focal as f64) as f32;
        let mut y = ((radians * 360.) as f64 / std::f64::consts::PI) as f32;
        let water =
            self.point_contents(imp, rd.vieworg, -1)? & q3_shared::surfaceflags::MASK_WATER != 0;
        if water {
            let phase = (self.cg.time as f64 / 1000. * 0.4 * std::f64::consts::TAU) as f32;
            let v = phase.sin();
            x += v;
            y -= v;
        }
        self.cg.refdef.fov_x = x;
        self.cg.refdef.fov_y = y;
        self.cg.zoom_sensitivity = if self.cg.zoomed { y / 75. } else { 1. };
        Ok(water)
    }
    /// `CG_DamageBlendBlob`.
    /// ioq3 fix: honor cg_blood when rendering damage on the screen.
    fn damage_blend_blob(&self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        let origin = self.cg.refdef.vieworg;
        let axis = self.cg.refdef.viewaxis;
        let elapsed = self.cg.time as f32 - self.cg.damage_time;
        if self.cv.cg_blood.integer != 0
            && self.cgs.glconfig.hardware_type != 3
            && self.cg.damage_value != 0.
            && elapsed > 0.
            && elapsed < DAMAGE_TIME as f32
        {
            imp.r_add_ref_entity_to_scene(&q3_shared::tr_types::RefEntity {
                re_type: q3_shared::tr_types::RT_SPRITE,
                renderfx: q3_shared::tr_types::RF_FIRST_PERSON,
                origin: origin + axis[0] * 8. - axis[1] * (self.cg.damage_x * 8.)
                    + axis[2] * (self.cg.damage_y * 8.),
                radius: self.cg.damage_value * 3.,
                custom_shader: self.cgs.media.view_blood_shader,
                shader_rgba: [
                    255,
                    255,
                    255,
                    (200. * (1. - elapsed / DAMAGE_TIME as f32)) as u8,
                ],
                ..Default::default()
            })?;
        }
        Ok(())
    }
    /// `CG_PowerupTimerSounds`.
    fn powerup_timer_sounds(&self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        for &until in &self.snap().ps.powerups {
            let left = until.saturating_sub(self.cg.time);
            if left > 0
                && left < POWERUP_BLINKS * POWERUP_BLINK_TIME
                && left / POWERUP_BLINK_TIME
                    != until.saturating_sub(self.cg.old_time) / POWERUP_BLINK_TIME
            {
                imp.s_start_sound(
                    None,
                    self.snap().ps.client_num,
                    CHAN_ITEM,
                    self.cgs.media.wear_off_sound,
                )?;
            }
        }
        Ok(())
    }
    /// `CG_TestModel_f`.
    pub fn test_model_f(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        let e = &mut self.cg.test_model_entity;
        *e = Default::default();
        if imp.argc() < 2 {
            return Ok(());
        }
        let path = imp.argv(1);
        self.cg.test_model_name = path[..path.floor_char_boundary(path.len().min(63))].to_owned();
        e.h_model = imp.r_register_model(&self.cg.test_model_name)?;
        if imp.argc() == 3 {
            e.backlerp = q3_shared::strings::atof(&imp.argv(2));
            e.frame = 1;
            e.oldframe = 0;
        }
        if e.h_model == 0 {
            imp.print("Can't register model\n");
            return Ok(());
        }
        e.origin = self.cg.refdef.vieworg + self.cg.refdef.viewaxis[0] * 100.;
        e.axis = q3_shared::math::angles_to_axis(q3_shared::math::Vec3([
            0.,
            180. + self.cg.refdef_view_angles[1],
            0.,
        ]));
        self.cg.test_gun = false;
        Ok(())
    }
    /// `CG_TestGun_f`.
    pub fn test_gun_f(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        self.test_model_f(imp)?;
        self.cg.test_gun = true;
        self.cg.test_model_entity.renderfx = q3_shared::tr_types::RF_MINLIGHT
            | q3_shared::tr_types::RF_DEPTHHACK
            | q3_shared::tr_types::RF_FIRST_PERSON;
        Ok(())
    }
    /// `CG_TestModelNextFrame_f`.
    pub fn test_model_next_frame_f(&mut self, imp: &mut dyn CgameImport) {
        let v = &mut self.cg.test_model_entity.frame;
        *v += 1;
        imp.print(&format!("frame {v}\n"));
    }
    /// `CG_TestModelPrevFrame_f`.
    pub fn test_model_prev_frame_f(&mut self, imp: &mut dyn CgameImport) {
        let v = &mut self.cg.test_model_entity.frame;
        *v = (*v - 1).max(0);
        imp.print(&format!("frame {v}\n"));
    }
    /// `CG_TestModelNextSkin_f`.
    pub fn test_model_next_skin_f(&mut self, imp: &mut dyn CgameImport) {
        let v = &mut self.cg.test_model_entity.skin_num;
        *v += 1;
        imp.print(&format!("skin {v}\n"));
    }
    /// `CG_TestModelPrevSkin_f`.
    pub fn test_model_prev_skin_f(&mut self, imp: &mut dyn CgameImport) {
        let v = &mut self.cg.test_model_entity.skin_num;
        *v = (*v - 1).max(0);
        imp.print(&format!("skin {v}\n"));
    }
    /// `CG_AddTestModel`.
    fn add_test_model(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        let e = &mut self.cg.test_model_entity;
        e.h_model = imp.r_register_model(&self.cg.test_model_name)?;
        if e.h_model == 0 {
            imp.print("Can't register model\n");
            return Ok(());
        }
        if self.cg.test_gun {
            let rd = &self.cg.refdef;
            e.axis = rd.viewaxis;
            e.origin = rd.vieworg
                + rd.viewaxis[0] * self.cv.cg_gun_x.value
                + rd.viewaxis[1] * self.cv.cg_gun_y.value
                + rd.viewaxis[2] * self.cv.cg_gun_z.value;
        }
        imp.r_add_ref_entity_to_scene(e)
    }

    /// `CG_PlayBufferedSounds`.
    fn play_buffered_sounds(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        if self.cg.sound_time < self.cg.time && self.cg.sound_buffer_out != self.cg.sound_buffer_in
        {
            let sound = self.cg.sound_buffer[self.cg.sound_buffer_out as usize];
            if sound == 0 {
                return Ok(());
            }
            imp.s_start_local_sound(sound, CHAN_ANNOUNCER)?;
            self.cg.sound_buffer[self.cg.sound_buffer_out as usize] = 0;
            self.cg.sound_buffer_out = (self.cg.sound_buffer_out + 1) % MAX_SOUNDBUFFER as i32;
            self.cg.sound_time = self.cg.time + 750;
        }
        Ok(())
    }

    /// `CG_CalcViewValues`.
    fn calc_view_values(&mut self, imp: &mut dyn CgameImport) -> Q3Result<bool> {
        self.cg.refdef = Default::default();
        self.calc_vrect(imp);
        let ps = self.cg.predicted_player_state;
        self.cg.refdef.vieworg = ps.origin;
        self.cg.refdef_view_angles = ps.viewangles;
        if ps.pm_type != q3_bg::PM_INTERMISSION {
            self.cg.bobcycle = (ps.bob_cycle & 128) >> 7;
            self.cg.bobfracsin = (((ps.bob_cycle & 127) as f64 / 127.) * std::f64::consts::PI)
                .sin()
                .abs() as f32;
            self.cg.xyspeed =
                (ps.velocity[0] * ps.velocity[0] + ps.velocity[1] * ps.velocity[1]).sqrt();
            if self.cv.cg_camera_orbit.integer != 0 && self.cg.time > self.cg.next_orbit_time {
                self.cg.next_orbit_time = self.cg.time + self.cv.cg_camera_orbit_delay.integer;
                self.cv.cg_third_person_angle.value += self.cv.cg_camera_orbit.value;
            }
            let decay = self.cv.cg_error_decay.value;
            if decay > 0. {
                let f = (decay - (self.cg.time - self.cg.predicted_error_time) as f32) / decay;
                if f > 0. && f < 1. {
                    self.cg.refdef.vieworg += self.cg.predicted_error * f;
                } else {
                    self.cg.predicted_error_time = 0;
                }
            }
            if self.cg.rendering_third_person {
                self.offset_third_person_view(imp)?;
            } else {
                self.offset_first_person_view();
            }
            if self.cg.hyperspace {
                self.cg.refdef.rdflags |=
                    q3_shared::tr_types::RDF_HYPERSPACE | q3_shared::tr_types::RDF_NOWORLDMODEL;
            }
        }
        self.cg.refdef.viewaxis = q3_shared::math::angles_to_axis(self.cg.refdef_view_angles);
        self.calc_fov(imp)
    }

    /// `CG_OffsetThirdPersonView`.
    fn offset_third_person_view(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        use q3_shared::math::{Vec3, angle_vectors};
        let ps = self.cg.predicted_player_state;
        let mut view = self.cg.refdef.vieworg;
        view[2] += ps.viewheight as f32;
        let mut angles = self.cg.refdef_view_angles;
        if ps.stats[q3_bg::STAT_HEALTH] <= 0 {
            angles[1] = ps.stats[q3_bg::STAT_DEAD_YAW] as f32;
        }
        let mut focus_angles = angles;
        focus_angles[0] = focus_angles[0].min(45.);
        let eye = view;
        let focus = eye + angle_vectors(focus_angles).0 * 512.;
        angles[0] *= 0.5;
        let (forward, right, _) = angle_vectors(angles);
        let orbit = self.cv.cg_third_person_angle.value;
        let (sin, cos) = orbit.to_radians().sin_cos();
        view[2] += 8.;
        view -= forward * (cos * self.cv.cg_third_person_range.value);
        view -= right * (sin * self.cv.cg_third_person_range.value);
        if self.cv.cg_camera_mode.integer == 0 {
            let bounds = Vec3([4.; 3]);
            let mask = q3_shared::surfaceflags::MASK_SOLID;
            let tr = self.trace(imp, eye, -bounds, bounds, view, ps.client_num, mask)?;
            if tr.fraction < 1. {
                view = tr.endpos;
                view[2] += (1. - tr.fraction) * 32.;
                view = self
                    .trace(imp, eye, -bounds, bounds, view, ps.client_num, mask)?
                    .endpos;
            }
        }
        let delta = focus - view;
        angles[0] = -delta[2]
            .atan2(delta[0].hypot(delta[1]).max(1.))
            .to_degrees();
        angles[1] -= orbit;

        self.cg.refdef_view_angles = angles;
        self.cg.refdef.vieworg = view;
        Ok(())
    }

    /// `CG_StepOffset`.
    fn step_offset(&mut self) {
        let age = self.cg.time - self.cg.step_time;
        if age < STEP_TIME {
            self.cg.refdef.vieworg[2] -=
                self.cg.step_change * (STEP_TIME - age) as f32 / STEP_TIME as f32;
        }
    }

    /// `CG_OffsetFirstPersonView`.
    /// ioq3 fix: omit the unused weapon kick angles and origin.
    fn offset_first_person_view(&mut self) {
        let ps = self.cg.predicted_player_state;
        if self.snap().ps.pm_type == q3_bg::PM_INTERMISSION {
            return;
        }
        if self.snap().ps.stats[q3_bg::STAT_HEALTH] <= 0 {
            self.cg.refdef_view_angles = q3_shared::math::Vec3([
                -15.,
                self.snap().ps.stats[q3_bg::STAT_DEAD_YAW] as f32,
                40.,
            ]);
            self.cg.refdef.vieworg[2] += ps.viewheight as f32;
            return;
        }
        let angles = &mut self.cg.refdef_view_angles;
        if self.cg.damage_time != 0. {
            let age = self.cg.time as f32 - self.cg.damage_time;
            let scale = if age < DAMAGE_DEFLECT_TIME as f32 {
                age / DAMAGE_DEFLECT_TIME as f32
            } else {
                (1. - (age - DAMAGE_DEFLECT_TIME as f32) / DAMAGE_RETURN_TIME as f32).max(0.)
            };
            angles[0] += scale * self.cg.v_dmg_pitch;
            angles[2] += scale * self.cg.v_dmg_roll;
        }
        angles[0] += ps.velocity.dot(self.cg.refdef.viewaxis[0]) * self.cv.cg_runpitch.value;
        angles[2] -= ps.velocity.dot(self.cg.refdef.viewaxis[1]) * self.cv.cg_runroll.value;
        let speed = self.cg.xyspeed.max(200.);
        let scale = if ps.pm_flags & q3_bg::PMF_DUCKED != 0 {
            3.
        } else {
            1.
        };
        angles[0] += self.cg.bobfracsin * self.cv.cg_bobpitch.value * speed * scale;
        let roll = self.cg.bobfracsin * self.cv.cg_bobroll.value * speed * scale;
        angles[2] += if self.cg.bobcycle & 1 != 0 {
            -roll
        } else {
            roll
        };
        let height = &mut self.cg.refdef.vieworg[2];
        *height += ps.viewheight as f32;
        let age = self.cg.time - self.cg.duck_time;
        if age < DUCK_TIME {
            *height -= self.cg.duck_change * (DUCK_TIME - age) as f32 / DUCK_TIME as f32;
        }
        *height += (self.cg.bobfracsin * self.cg.xyspeed * self.cv.cg_bobup.value).min(6.);
        let age = self.cg.time - self.cg.land_time;
        if age < LAND_DEFLECT_TIME {
            *height += self.cg.land_change * (age as f32 / LAND_DEFLECT_TIME as f32);
        } else if age < LAND_DEFLECT_TIME + LAND_RETURN_TIME {
            *height += self.cg.land_change
                * (1. - (age - LAND_DEFLECT_TIME) as f32 / LAND_RETURN_TIME as f32);
        }
        self.step_offset();
    }
}
