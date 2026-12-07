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
        self.process_snapshots(imp)?;
        let Some(slot) = self.cg.snap else {
            return self.draw_information(imp);
        };
        self.cg.frametime = (self.cg.time - self.cg.old_time).max(0);

        self.add_lagometer_frame_info();
        self.cg.client_frame += 1;
        self.build_solid_list();
        self.predict_player_state(imp)?;
        for &until in &self.snap().ps.powerups {
            let left = until.saturating_sub(self.cg.time);
            if left > 0
                && left < POWERUP_BLINKS * POWERUP_BLINK_TIME
                && left / POWERUP_BLINK_TIME != until.saturating_sub(self.cg.old_time) / POWERUP_BLINK_TIME
            {
                imp.s_start_sound(
                    None,
                    self.snap().ps.client_num,
                    CHAN_ITEM,
                    self.cgs.media.wear_off_sound,
                )?;
            }
        }
        self.cg.old_time = self.cg.time;
        let ps = self.cg.predicted_player_state;
        let size = if ps.pm_type == q3_bg::PM_INTERMISSION {
            100
        } else {
            self.cv.cg_viewsize.integer.clamp(30, 100)
        };
        let (origin, angles) = self.camera(imp, &ps)?;
        self.cg.refdef_view_angles = angles;
        let gl = &self.cgs.glconfig;
        let rd = &mut self.cg.refdef;
        rd.width = (gl.vid_width * size / 100 & !1).max(2);
        rd.height = (gl.vid_height * size / 100 & !1).max(2);
        rd.x = (gl.vid_width - rd.width) / 2;
        rd.y = (gl.vid_height - rd.height) / 2;
        rd.vieworg = origin;
        rd.viewaxis = q3_shared::math::angles_to_axis(angles);
        let normal = if self.cgs.dmflags & q3_bg::DF_FIXED_FOV != 0 {
            90.
        } else {
            self.cv.cg_fov.value.clamp(1., 160.)
        };
        let zoom = self.cv.cg_zoom_fov.value.clamp(1., 160.);
        let fraction = ((self.cg.time - self.cg.zoom_time) as f32 / ZOOM_TIME as f32).clamp(0., 1.);
        rd.fov_x = if ps.pm_type == q3_bg::PM_INTERMISSION {
            90.
        } else if self.cg.zoomed {
            normal + (zoom - normal) * fraction
        } else if self.cg.zoom_time > 0 {
            zoom + (normal - zoom) * fraction
        } else {
            normal
        };
        rd.fov_y = 2.
            * ((rd.fov_x.to_radians() * 0.5).tan() * rd.height as f32 / rd.width as f32)
                .atan()
                .to_degrees();
        rd.areamask = self.cg.active_snapshots[slot].areamask;
        rd.time = self.cg.time;

        imp.r_clear_scene();
        imp.s_clear_looping_sounds(false);
        let (origin, axis) = (rd.vieworg, rd.viewaxis);
        let in_water = self.point_contents(imp, origin, ps.client_num)? & q3_shared::surfaceflags::MASK_WATER != 0;
        if in_water {
            let wave = (self.cg.time as f32 * 0.0004 * std::f32::consts::TAU).sin();
            self.cg.refdef.fov_x += wave;
            self.cg.refdef.fov_y -= wave;
        }
        imp.set_user_cmd_value(
            self.cg.weapon_select,
            if self.cg.zoomed { self.cg.refdef.fov_y / 75. } else { 1. },
        );
        imp.s_respatialize(ps.client_num, origin, axis, i32::from(in_water));
        let elapsed = self.cg.time as f32 - self.cg.damage_time;
        if !self.cg.rendering_third_person && self.cg.damage_value > 0. && elapsed > 0. && elapsed < DAMAGE_TIME as f32
        {
            imp.r_add_ref_entity_to_scene(&q3_shared::tr_types::RefEntity {
                re_type: q3_shared::tr_types::RT_SPRITE,
                renderfx: q3_shared::tr_types::RF_FIRST_PERSON,
                origin: origin + axis[0] * 8. - axis[1] * (self.cg.damage_x * 8.) + axis[2] * (self.cg.damage_y * 8.),
                radius: self.cg.damage_value * 3.,
                custom_shader: self.cgs.media.view_blood_shader,
                shader_rgba: [255, 255, 255, (200. * (1. - elapsed / DAMAGE_TIME as f32)) as u8],
                ..Default::default()
            })?;
        }
        if self.cg.sound_time < self.cg.time && self.cg.sound_buffer_out != self.cg.sound_buffer_in {
            let sound = self.cg.sound_buffer[self.cg.sound_buffer_out as usize];
            imp.s_start_local_sound(sound, CHAN_ANNOUNCER)?;
            self.cg.sound_buffer_out = (self.cg.sound_buffer_out + 1) % MAX_SOUNDBUFFER as i32;
            self.cg.sound_time = self.cg.time + 750;
        }
        self.cg.refdef.rdflags = if self.cg.hyperspace {
            q3_shared::tr_types::RDF_HYPERSPACE | q3_shared::tr_types::RDF_NOWORLDMODEL
        } else {
            0
        };
        self.cg.bobcycle = (ps.bob_cycle & 128) >> 7;
        self.cg.bobfracsin = ((ps.bob_cycle & 127) as f32 * std::f32::consts::PI / 127.).sin().abs();
        self.cg.xyspeed = ps.velocity[0].hypot(ps.velocity[1]);
        {
            let c = &mut self.cg_entities[PREDICTED_ENTITY];
            let mut animation_state = ps;
            q3_bg::bg_player_state_to_entity_state(&mut animation_state, &mut c.current_state, false);
            c.lerp_origin = ps.origin;
            c.lerp_angles = ps.viewangles;
        }
        if !self.cg.hyperspace && self.cg_entities[PREDICTED_ENTITY].current_state.e_type == q3_bg::ET_PLAYER {
            self.player(imp, PREDICTED_ENTITY)?;
        }
        if !self.cg.hyperspace {
            self.add_packet_entities(imp)?;
            self.add_marks(imp)?;
            self.add_local_entities(imp)?;
            self.add_particles(imp)?;
        }
        if !self.cg.rendering_third_person && !self.cg.test_gun {
            self.add_view_weapon(imp, &ps)?;
        }
        if self.cg.test_model_entity.h_model != 0 {
            let mut e = self.cg.test_model_entity;
            if self.cg.test_gun {
                let rd = &self.cg.refdef;
                e.axis = rd.viewaxis;
                e.origin = rd.vieworg
                    + rd.viewaxis[0] * self.cv.cg_gun_x.value
                    + rd.viewaxis[1] * self.cv.cg_gun_y.value
                    + rd.viewaxis[2] * self.cv.cg_gun_z.value;
            }
            imp.r_add_ref_entity_to_scene(&e)?;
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
    fn camera(
        &mut self,
        imp: &mut dyn CgameImport,
        ps: &q3_shared::state::PlayerState,
    ) -> Q3Result<(q3_shared::math::Vec3, q3_shared::math::Vec3)> {
        use q3_shared::math::{Vec3, angle_vectors};
        let mut view = ps.origin;
        let mut angles = ps.viewangles;
        self.cg.rendering_third_person = false;
        if matches!(ps.pm_type, q3_bg::PM_INTERMISSION | q3_bg::PM_SPINTERMISSION) {
            return Ok((view, angles));
        }
        let decay = self.cv.cg_error_decay.value;
        if decay > 0. {
            let f = 1. - (self.cg.time - self.cg.predicted_error_time) as f32 / decay;
            if f > 0. && f < 1. {
                view += self.cg.predicted_error * f;
            } else {
                self.cg.predicted_error_time = 0;
            }
        }
        if self.cv.cg_camera_orbit.integer != 0 && self.cg.time > self.cg.next_orbit_time {
            self.cg.next_orbit_time = self.cg.time + self.cv.cg_camera_orbit_delay.integer;
            self.cv.cg_third_person_angle.value += self.cv.cg_camera_orbit.value;
        }
        view[2] += ps.viewheight as f32;
        self.cg.rendering_third_person = self.cv.cg_third_person.integer != 0 || ps.stats[q3_bg::STAT_HEALTH] <= 0;
        if self.cg.rendering_third_person {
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
            view -= (forward * cos + right * sin) * self.cv.cg_third_person_range.value;
            if self.cv.cg_camera_mode.integer == 0 {
                let bounds = Vec3([4.; 3]);
                let mask = q3_shared::surfaceflags::MASK_SOLID;
                let tr = self.trace(imp, eye, -bounds, bounds, view, ps.client_num, mask)?;
                if tr.fraction < 1. {
                    view = tr.endpos;
                    view[2] += (1. - tr.fraction) * 32.;
                    view = self.trace(imp, eye, -bounds, bounds, view, ps.client_num, mask)?.endpos;
                }
            }
            let delta = focus - view;
            angles[0] = -delta[2].atan2(delta[0].hypot(delta[1]).max(1.)).to_degrees();
            angles[1] -= orbit;
        } else {
            // CG_CalcViewValues clears refdef before applying the first-person offsets.
            // Its movement projections onto refdef.viewaxis are zero at this point.
            angles += self.cg.kick_angles;
            view += self.cg.kick_origin;
            let bob = ((ps.bob_cycle & 127) as f32 * std::f32::consts::PI / 127.).sin().abs();
            let speed = ps.velocity[0].hypot(ps.velocity[1]);
            let scale = if ps.pm_flags & q3_bg::PMF_DUCKED != 0 { 3. } else { 1. };
            angles[0] += bob * speed.max(200.) * self.cv.cg_bobpitch.value * scale;
            angles[2] += bob
                * speed.max(200.)
                * self.cv.cg_bobroll.value
                * scale
                * if ps.bob_cycle & 128 != 0 { -1. } else { 1. };
            view[2] += (bob * speed * self.cv.cg_bobup.value).min(6.);
            let residual = |start, span| (1. - (self.cg.time - start) as f32 / span as f32).clamp(0., 1.);
            view[2] -= self.cg.duck_change * residual(self.cg.duck_time, DUCK_TIME)
                + self.cg.step_change * residual(self.cg.step_time, STEP_TIME);
            let dt = self.cg.time - self.cg.land_time;
            if dt < LAND_DEFLECT_TIME {
                view[2] += self.cg.land_change * dt as f32 / LAND_DEFLECT_TIME as f32;
            } else {
                view[2] += self.cg.land_change * residual(self.cg.land_time + LAND_DEFLECT_TIME, LAND_RETURN_TIME);
            }
            let age = self.cg.time as f32 - self.cg.damage_time;
            let kick = if age < DAMAGE_DEFLECT_TIME as f32 {
                age / DAMAGE_DEFLECT_TIME as f32
            } else {
                (1. - (age - DAMAGE_DEFLECT_TIME as f32) / DAMAGE_RETURN_TIME as f32).max(0.)
            };
            angles[0] += kick * self.cg.v_dmg_pitch;
            angles[2] += kick * self.cg.v_dmg_roll;
        }
        Ok((view, angles))
    }
}
