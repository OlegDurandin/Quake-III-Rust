//! Player entities: client info, models, animation, powerups (port of
//! `code/cgame/cg_players.c`).

use q3_common::error::Q3Result;
use q3_shared::math::{Vec3, angles_to_axis};
use q3_shared::state::EntityState;
use q3_shared::tr_types::RefEntity;

use crate::CgameImport;
use crate::local::*;

const PLAYER_SOUNDS: [&str; 13] = [
    "death1.wav",
    "death2.wav",
    "death3.wav",
    "jump1.wav",
    "pain25_1.wav",
    "pain50_1.wav",
    "pain75_1.wav",
    "pain100_1.wav",
    "falling1.wav",
    "gasp.wav",
    "drown.wav",
    "fall1.wav",
    "taunt.wav",
];

impl Cg {
    /// `CG_Player`.
    pub fn player(&mut self, imp: &mut dyn CgameImport, cent: usize) -> Q3Result<()> {
        let s = self.cg_entities[cent].current_state;
        let ci = self
            .cgs
            .clientinfo
            .get(s.client_num as usize)
            .ok_or_else(|| imp.error("Bad clientNum on player entity"))?;
        if !ci.info_valid {
            return Ok(());
        }
        let team = ci.team;
        let mut renderfx = q3_shared::tr_types::RF_LIGHTING_ORIGIN;
        if s.number == self.snap().ps.client_num {
            if !self.cg.rendering_third_person {
                renderfx |= q3_shared::tr_types::RF_THIRD_PERSON;
            } else if self.cv.cg_camera_mode.integer != 0 {
                return Ok(());
            }
        }
        let [leg_axis, torso_axis, head_axis] = self.player_angles(imp, cent)?;
        let ci = &self.cgs.clientinfo[s.client_num as usize];
        let origin = self.cg_entities[cent].lerp_origin;
        let mut legs = RefEntity {
            axis: leg_axis,
            h_model: ci.legs_model,
            custom_skin: ci.legs_skin,
            origin,
            oldorigin: origin,
            lighting_origin: origin,
            renderfx,
            ..Default::default()
        };
        let mut torso = RefEntity {
            axis: torso_axis,
            h_model: ci.torso_model,
            custom_skin: ci.torso_skin,
            lighting_origin: origin,
            renderfx,
            ..Default::default()
        };
        let mut head = RefEntity {
            axis: head_axis,
            h_model: ci.head_model,
            custom_skin: ci.head_skin,
            lighting_origin: origin,
            renderfx,
            ..Default::default()
        };
        self.player_animation(imp, cent, &mut legs, &mut torso)?;
        self.player_sprites(imp, cent)?;
        if let Some(plane) = self.player_shadow(imp, cent)? {
            for part in [&mut legs, &mut torso, &mut head] {
                part.shadow_plane = plane;
                if self.cv.cg_shadows.integer == 3 {
                    part.renderfx |= q3_shared::tr_types::RF_SHADOW_PLANE;
                }
            }
        }
        self.player_splash(imp, origin)?;
        self.add_ref_entity_with_powerups(imp, &mut legs, &s, team)?;
        if legs.h_model == 0 || torso.h_model == 0 {
            return Ok(());
        }
        self.position_rotated_entity_on_tag(imp, &mut torso, &legs, legs.h_model, "tag_torso");
        self.add_ref_entity_with_powerups(imp, &mut torso, &s, team)?;
        if head.h_model == 0 {
            return Ok(());
        }
        self.position_rotated_entity_on_tag(imp, &mut head, &torso, torso.h_model, "tag_head");
        self.add_ref_entity_with_powerups(imp, &mut head, &s, team)?;
        self.add_player_weapon(imp, &torso, None, cent, team)?;
        self.player_powerups(imp, cent, &torso)
    }

    /// `CG_PlayerAngles`. ioq3 fix: allow idle torso yaw drift with TORSO_STAND2.
    fn player_angles(&mut self, imp: &mut dyn CgameImport, cent: usize) -> Q3Result<[q3_shared::math::Axis; 3]> {
        use q3_shared::math::angles_subtract;
        let c = &mut self.cg_entities[cent];
        let s = c.current_state;
        let ci = &self.cgs.clientinfo[s.client_num as usize];
        let mut head_angles = c.lerp_angles;
        head_angles[1] = q3_shared::math::angle_mod(head_angles[1]);
        let moving = s.legs_anim & !q3_bg::ANIM_TOGGLEBIT != q3_bg::LEGS_IDLE
            || !matches!(
                s.torso_anim & !q3_bg::ANIM_TOGGLEBIT,
                q3_bg::TORSO_STAND | q3_bg::TORSO_STAND2
            );
        c.pe.legs.yawing |= moving;
        c.pe.torso.yawing |= moving;
        c.pe.torso.pitching |= moving;
        let offset = if s.e_flags & q3_bg::EF_DEAD == 0 {
            [0., 22., 45., -22., 0., 22., -45., -22.]
                .get((s.angles2[1] as i32) as usize)
                .copied()
                .ok_or_else(|| imp.error("Bad player movement angle"))?
        } else {
            0.
        };
        let dt = self.cg.frametime;
        let speed = self.cv.cg_swing_speed.value;
        swing_angles(
            head_angles[1] + offset,
            40.,
            90.,
            speed,
            dt,
            &mut c.pe.legs.yaw_angle,
            &mut c.pe.legs.yawing,
        );
        swing_angles(
            head_angles[1] + offset * 0.25,
            25.,
            90.,
            speed,
            dt,
            &mut c.pe.torso.yaw_angle,
            &mut c.pe.torso.yawing,
        );
        swing_angles(
            (if head_angles[0] > 180. {
                head_angles[0] - 360.
            } else {
                head_angles[0]
            }) * 0.75,
            15.,
            30.,
            0.1,
            dt,
            &mut c.pe.torso.pitch_angle,
            &mut c.pe.torso.pitching,
        );
        let mut leg_angles = Vec3([0., c.pe.legs.yaw_angle, 0.]);
        let mut torso_angles = Vec3([
            if ci.fixedtorso { 0. } else { c.pe.torso.pitch_angle },
            c.pe.torso.yaw_angle,
            0.,
        ]);
        let (velocity, speed) = s.pos.tr_delta.normalized();
        if speed != 0. {
            let axis = angles_to_axis(leg_angles);
            let scale = speed * 0.05;
            leg_angles[2] -= scale * velocity.dot(axis[1]);
            leg_angles[0] += scale * velocity.dot(axis[0]);
        }
        if ci.fixedlegs {
            leg_angles = Vec3([0., torso_angles[1], 0.]);
        }
        add_pain_twitch(c, self.cg.time, &mut torso_angles);
        Ok([
            angles_to_axis(leg_angles),
            angles_to_axis(angles_subtract(torso_angles, leg_angles)),
            angles_to_axis(angles_subtract(head_angles, torso_angles)),
        ])
    }

    /// `CG_PlayerAnimation`.
    fn player_animation(
        &mut self,
        imp: &mut dyn CgameImport,
        cent: usize,
        legs: &mut RefEntity,
        torso: &mut RefEntity,
    ) -> Q3Result<()> {
        let c = &mut self.cg_entities[cent];
        let s = c.current_state;
        let ci = &self.cgs.clientinfo[s.client_num as usize];
        let legs_animation = if c.pe.legs.yawing && s.legs_anim & !q3_bg::ANIM_TOGGLEBIT == q3_bg::LEGS_IDLE {
            q3_bg::LEGS_TURN
        } else {
            s.legs_anim
        };
        let speed_scale = if s.powerups & (1 << q3_bg::PW_HASTE) != 0 {
            1.5
        } else {
            1.
        };
        for (lf, number, re) in [
            (&mut c.pe.legs, legs_animation, legs),
            (&mut c.pe.torso, s.torso_anim, torso),
        ] {
            if self.cv.cg_no_player_anims.integer == 0 {
                if self.cv.cg_anim_speed.integer == 0 {
                    lf.old_frame = 0;
                    lf.frame = 0;
                    lf.backlerp = 0.;
                } else {
                    run_lerp_frame(
                        imp,
                        ci,
                        lf,
                        number,
                        self.cg.time,
                        speed_scale,
                        self.cv.cg_debug_anim.integer != 0,
                    )?;
                }
                re.oldframe = lf.old_frame;
                re.frame = lf.frame;
                re.backlerp = lf.backlerp;
            }
        }
        Ok(())
    }

    /// `CG_PlayerShadow`.
    fn player_shadow(&mut self, imp: &mut dyn CgameImport, cent: usize) -> Q3Result<Option<f32>> {
        let s = self.cg_entities[cent].current_state;
        let origin = self.cg_entities[cent].lerp_origin;
        if self.cv.cg_shadows.integer != 0 && s.powerups & (1 << q3_bg::PW_INVIS) == 0 {
            let hit = imp.cm_box_trace(
                origin,
                origin - Vec3([0., 0., 128.]),
                Vec3([-15., -15., 0.]),
                Vec3([15., 15., 2.]),
                0,
                q3_shared::surfaceflags::MASK_PLAYERSOLID,
            )?;
            if hit.fraction < 1. && !hit.startsolid && !hit.allsolid {
                let alpha = 1. - hit.fraction;
                if self.cv.cg_shadows.integer == 1 {
                    self.impact_mark(
                        imp,
                        self.cgs.media.shadow_mark_shader,
                        hit.endpos,
                        hit.plane.normal,
                        self.cg_entities[cent].pe.legs.yaw_angle,
                        alpha,
                        alpha,
                        alpha,
                        1.,
                        false,
                        24.,
                        true,
                    )?;
                }
                return Ok(Some(hit.endpos[2] + 1.));
            }
        }
        Ok(None)
    }

    /// `CG_PlayerFloatSprite`.
    fn player_float_sprite(&self, imp: &mut dyn CgameImport, cent: usize, shader: i32) -> Q3Result<()> {
        let c = &self.cg_entities[cent];
        let renderfx = if c.current_state.number == self.snap().ps.client_num && !self.cg.rendering_third_person {
            q3_shared::tr_types::RF_THIRD_PERSON
        } else {
            0
        };
        imp.r_add_ref_entity_to_scene(&RefEntity {
            re_type: q3_shared::tr_types::RT_SPRITE,
            origin: c.lerp_origin + Vec3([0., 0., 48.]),
            custom_shader: shader,
            radius: 10.,
            renderfx,
            shader_rgba: [255; 4],
            ..Default::default()
        })
    }

    /// `CG_PlayerSprites`.
    fn player_sprites(&self, imp: &mut dyn CgameImport, cent: usize) -> Q3Result<()> {
        let s = self.cg_entities[cent].current_state;
        let team = self.cgs.clientinfo[s.client_num as usize].team;
        let m = &self.cgs.media;

        for (flag, shader) in [
            (q3_bg::EF_CONNECTION, m.connection_shader),
            (q3_bg::EF_TALK, m.balloon_shader),
            (q3_bg::EF_AWARD_IMPRESSIVE, m.medal_impressive),
            (q3_bg::EF_AWARD_EXCELLENT, m.medal_excellent),
            (q3_bg::EF_AWARD_GAUNTLET, m.medal_gauntlet),
            (q3_bg::EF_AWARD_DEFEND, m.medal_defend),
            (q3_bg::EF_AWARD_ASSIST, m.medal_assist),
            (q3_bg::EF_AWARD_CAP, m.medal_capture),
        ] {
            if s.e_flags & flag != 0 {
                return self.player_float_sprite(imp, cent, shader);
            }
        }
        if self.cgs.gametype >= q3_bg::GT_TEAM
            && self.cv.cg_draw_friend.integer != 0
            && team == self.snap().ps.persistant[q3_bg::PERS_TEAM]
            && s.e_flags & q3_bg::EF_DEAD == 0
        {
            return self.player_float_sprite(imp, cent, m.friend_shader);
        }
        Ok(())
    }

    /// `CG_HasteTrail`.
    fn haste_trail(&mut self, cent: usize) {
        let c = &mut self.cg_entities[cent];
        if c.trail_time <= self.cg.time
            && matches!(
                c.pe.legs.animation_number & !q3_bg::ANIM_TOGGLEBIT,
                q3_bg::LEGS_RUN | q3_bg::LEGS_BACK
            )
        {
            c.trail_time = (c.trail_time + 100).max(self.cg.time);
            let origin = c.lerp_origin;
            let puff = self.smoke_puff(
                origin - Vec3([0., 0., 16.]),
                Vec3::ZERO,
                8.,
                1.,
                1.,
                1.,
                1.,
                500.,
                self.cg.time,
                0,
                0,
                self.cgs.media.haste_puff_shader,
            );
            self.local_ents.ents[puff].le_type = LE_SCALE_FADE;
        }
    }

    /// `CG_TrailItem`.
    fn trail_item(&self, imp: &mut dyn CgameImport, cent: usize, h_model: i32) -> Q3Result<()> {
        let c = &self.cg_entities[cent];
        let yaw = c.lerp_angles[1];
        let origin = c.lerp_origin - angles_to_axis(Vec3([0., yaw, 0.]))[0] * 16. + Vec3([0., 0., 16.]);
        imp.r_add_ref_entity_to_scene(&RefEntity {
            origin,
            h_model,
            axis: angles_to_axis(Vec3([0., yaw + 90., 0.])),
            ..Default::default()
        })
    }

    /// `CG_PlayerFlag`.
    fn player_flag(&mut self, imp: &mut dyn CgameImport, cent: usize, skin: i32, torso: &RefEntity) -> Q3Result<()> {
        let mut pole = RefEntity {
            h_model: self.cgs.media.flag_pole_model,
            lighting_origin: torso.lighting_origin,
            shadow_plane: torso.shadow_plane,
            renderfx: torso.renderfx,
            ..Default::default()
        };
        self.position_entity_on_tag(imp, &mut pole, torso, torso.h_model, "tag_flag");
        imp.r_add_ref_entity_to_scene(&pole)?;
        let c = &mut self.cg_entities[cent];
        let s = c.current_state;
        let legs = s.legs_anim & !q3_bg::ANIM_TOGGLEBIT;
        let idle = matches!(legs, q3_bg::LEGS_IDLE | q3_bg::LEGS_IDLECR);
        let anim = if idle || matches!(legs, q3_bg::LEGS_WALK | q3_bg::LEGS_WALKCR) {
            q3_bg::FLAG_STAND
        } else {
            q3_bg::FLAG_RUN
        };
        let lf = &mut c.pe.flag;
        if !idle {
            let dir = (s.pos.tr_delta + Vec3([0., 0., 100.])).normalized().0;
            if pole.axis[2].dot(dir).abs() < 0.9 {
                let angle = pole.axis[0].dot(dir).clamp(-1., 1.).acos().to_degrees();
                let yaw = if pole.axis[1].dot(dir) < 0. {
                    360. - angle
                } else {
                    angle
                };
                swing_angles(
                    yaw,
                    25.,
                    90.,
                    0.15,
                    self.cg.frametime,
                    &mut lf.yaw_angle,
                    &mut lf.yawing,
                );
            }
        }
        if self.cv.cg_anim_speed.integer == 0 {
            lf.old_frame = 0;
            lf.frame = 0;
            lf.backlerp = 0.;
        } else {
            run_lerp_frame(
                imp,
                &self.cgs.clientinfo[s.client_num as usize],
                lf,
                anim,
                self.cg.time,
                1.,
                self.cv.cg_debug_anim.integer != 0,
            )?;
        }
        let mut flag = RefEntity {
            h_model: self.cgs.media.flag_flap_model,
            custom_skin: skin,
            lighting_origin: torso.lighting_origin,
            shadow_plane: torso.shadow_plane,
            renderfx: torso.renderfx,
            axis: angles_to_axis(Vec3([0., lf.yaw_angle, 0.])),
            oldframe: lf.old_frame,
            frame: lf.frame,
            backlerp: lf.backlerp,
            ..Default::default()
        };
        self.position_rotated_entity_on_tag(imp, &mut flag, &pole, pole.h_model, "tag_flag");
        imp.r_add_ref_entity_to_scene(&flag)
    }

    /// `CG_PlayerPowerups`.
    fn player_powerups(&mut self, imp: &mut dyn CgameImport, cent: usize, torso: &RefEntity) -> Q3Result<()> {
        let s = self.cg_entities[cent].current_state;
        if s.powerups == 0 {
            return Ok(());
        }
        let origin = self.cg_entities[cent].lerp_origin;
        if s.powerups & (1 << q3_bg::PW_QUAD) != 0 {
            imp.r_add_light_to_scene(origin, (200 + (self.rand() & 31)) as f32, 0.2, 0.2, 1.);
        }
        let m = &self.cgs.media;
        // our fix: no loop for a missing sound (see `entity_effects`)
        if s.powerups & (1 << q3_bg::PW_FLIGHT) != 0 && m.flight_sound != 0 {
            imp.s_add_looping_sound(s.number, origin, Vec3::ZERO, m.flight_sound)?;
        }
        for (power, model, skin, color) in [
            (
                q3_bg::PW_REDFLAG,
                m.red_flag_model,
                m.red_flag_flap_skin,
                [1., 0.2, 0.2],
            ),
            (
                q3_bg::PW_BLUEFLAG,
                m.blue_flag_model,
                m.blue_flag_flap_skin,
                [0.2, 0.2, 1.],
            ),
            (
                q3_bg::PW_NEUTRALFLAG,
                m.neutral_flag_model,
                m.neutral_flag_flap_skin,
                [1.; 3],
            ),
        ] {
            if s.powerups & (1 << power) != 0 {
                if self.cgs.clientinfo[s.client_num as usize].new_anims {
                    self.player_flag(imp, cent, skin, torso)?;
                } else {
                    self.trail_item(imp, cent, model)?;
                }
                imp.r_add_light_to_scene(origin, (200 + (self.rand() & 31)) as f32, color[0], color[1], color[2]);
            }
        }
        if s.powerups & (1 << q3_bg::PW_HASTE) != 0 {
            self.haste_trail(cent);
        }
        Ok(())
    }

    /// `CG_LightVerts`.
    pub fn light_verts(
        &self,
        imp: &mut dyn CgameImport,
        normal: Vec3,
        verts: &mut [q3_shared::tr_types::PolyVert],
    ) -> bool {
        if let Some(first) = verts.first() {
            let (ambient, directed, dir) = imp.r_light_for_point(first.xyz).unwrap_or_default();
            let incoming = normal.dot(dir);
            for v in verts {
                for j in 0..3 {
                    v.modulate[j] = if incoming <= 0. {
                        ambient[j] as i32 as u8
                    } else {
                        ((ambient[j] + incoming * directed[j]) as i32).min(255) as u8
                    };
                }
                v.modulate[3] = 255;
            }
        }
        true
    }

    /// `CG_PlayerSplash`. ioq3 fix: include transformed brush entities in the contents queries.
    fn player_splash(&self, imp: &mut dyn CgameImport, origin: q3_shared::math::Vec3) -> Q3Result<()> {
        use q3_shared::{
            math::Vec3,
            surfaceflags::{CONTENTS_SOLID, MASK_WATER},
            tr_types::PolyVert,
        };
        if self.cv.cg_shadows.integer == 0 {
            return Ok(());
        }
        let feet = origin - Vec3([0., 0., 24.]);
        let head = origin + Vec3([0., 0., 32.]);
        if self.point_contents(imp, feet, 0)? & MASK_WATER == 0
            || self.point_contents(imp, head, 0)? & (MASK_WATER | CONTENTS_SOLID) != 0
        {
            return Ok(());
        }
        let trace = imp.cm_box_trace(head, feet, Vec3::ZERO, Vec3::ZERO, 0, MASK_WATER)?;
        if trace.fraction < 1. {
            let verts = [[0., 0.], [0., 1.], [1., 1.], [1., 0.]].map(|st| PolyVert {
                xyz: trace.endpos + Vec3([64. * st[0] - 32., 64. * st[1] - 32., 0.]),
                st,
                modulate: [255; 4],
            });
            imp.r_add_poly_to_scene(self.cgs.media.wake_mark_shader, &verts)?;
        }
        Ok(())
    }

    /// `CG_ResetPlayerEntity`: a player just came into view or teleported,
    /// so reset all animation info.
    /// ioq3 fix: print yaw as a floating-point value.
    pub fn reset_player_entity(&mut self, imp: &mut dyn CgameImport, cent: usize) -> Q3Result<()> {
        let c = &mut self.cg_entities[cent];
        c.error_time = -99999;
        c.extrapolated = false;
        let ci = self
            .cgs
            .clientinfo
            .get(c.current_state.client_num as usize)
            .ok_or_else(|| imp.error("Invalid client number"))?;
        let debug = self.cv.cg_debug_anim.integer != 0;
        clear_lerp_frame(imp, ci, &mut c.pe.legs, c.current_state.legs_anim, self.cg.time, debug)?;
        clear_lerp_frame(
            imp,
            ci,
            &mut c.pe.torso,
            c.current_state.torso_anim,
            self.cg.time,
            debug,
        )?;
        c.lerp_origin = q3_bg::bg_evaluate_trajectory(&c.current_state.pos, self.cg.time)?;
        c.lerp_angles = q3_bg::bg_evaluate_trajectory(&c.current_state.apos, self.cg.time)?;
        c.raw_origin = c.lerp_origin;
        c.raw_angles = c.lerp_angles;
        c.pe.legs = LerpFrame::default();
        c.pe.torso = LerpFrame::default();
        c.pe.legs.yaw_angle = c.raw_angles[1];
        c.pe.torso.yaw_angle = c.raw_angles[1];
        c.pe.torso.pitch_angle = c.raw_angles[0];
        if self.cv.cg_debug_position.integer != 0 {
            imp.print(&format!(
                "{} ResetPlayerEntity yaw={:.6}\n",
                c.current_state.number, c.pe.torso.yaw_angle
            ));
        }
        Ok(())
    }

    /// `CG_AddRefEntityWithPowerups`: adds a piece with modifications or
    /// duplications for powerups. Also called by CG_Missile for quad
    /// rockets, but nobody can tell...
    pub fn add_ref_entity_with_powerups(
        &self,
        imp: &mut dyn CgameImport,
        ent: &mut RefEntity,
        state: &EntityState,
        team: i32,
    ) -> Q3Result<()> {
        let mask = state.powerups;
        if mask & (1 << q3_bg::PW_INVIS) != 0 {
            ent.custom_shader = self.cgs.media.invis_shader;
            imp.r_add_ref_entity_to_scene(ent)?;
        } else {
            imp.r_add_ref_entity_to_scene(ent)?;
            if mask & (1 << q3_bg::PW_QUAD) != 0 {
                ent.custom_shader = if team == q3_bg::TEAM_RED {
                    self.cgs.media.red_quad_shader
                } else {
                    self.cgs.media.quad_shader
                };
                imp.r_add_ref_entity_to_scene(ent)?;
            }
            if mask & (1 << q3_bg::PW_REGEN) != 0 && self.cg.time / 100 % 10 == 1 {
                ent.custom_shader = self.cgs.media.regen_shader;
                imp.r_add_ref_entity_to_scene(ent)?;
            }
            if mask & (1 << q3_bg::PW_BATTLESUIT) != 0 {
                ent.custom_shader = self.cgs.media.battle_suit_shader;
                imp.r_add_ref_entity_to_scene(ent)?;
            }
        }
        Ok(())
    }

    /// `CG_NewClientInfo`.
    pub fn new_client_info(&mut self, imp: &mut dyn CgameImport, client_num: usize) -> Q3Result<()> {
        use q3_shared::info::value_for_key;
        let cfg = self.config_string(q3_bg::CS_PLAYERS + client_num);
        let mut ci = ClientInfo::default();
        if !cfg.is_empty() {
            ci.name = value_for_key(cfg, "n").to_owned();
            ci.color1 = color_from_string(value_for_key(cfg, "c1"));
            ci.color2 = color_from_string(value_for_key(cfg, "c2"));
            ci.team_task = q3_shared::strings::atoi(value_for_key(cfg, "tt"));
            ci.team_leader = q3_shared::strings::atoi(value_for_key(cfg, "tl")) != 0;
            ci.red_team = value_for_key(cfg, "g_redteam").to_owned();
            ci.blue_team = value_for_key(cfg, "g_blueteam").to_owned();
            ci.team = q3_shared::strings::atoi(value_for_key(cfg, "t"));
            ci.bot_skill = q3_shared::strings::atoi(value_for_key(cfg, "skill"));
            ci.handicap = q3_shared::strings::atoi(value_for_key(cfg, "hc"));
            ci.wins = q3_shared::strings::atoi(value_for_key(cfg, "w"));
            ci.losses = q3_shared::strings::atoi(value_for_key(cfg, "l"));
            let team_game = self.cgs.gametype >= q3_bg::GT_TEAM;
            for (field, var, model, skin) in [
                ("model", "model", &mut ci.model_name, &mut ci.skin_name),
                ("hmodel", "headmodel", &mut ci.head_model_name, &mut ci.head_skin_name),
            ] {
                let spec = value_for_key(cfg, field);
                let forced;
                let chosen = if self.cv.cg_force_model.integer == 0 {
                    spec
                } else if team_game {
                    default_team_model()
                } else {
                    forced = imp.cvar_variable_string(var);
                    &forced
                };
                let (name, skin_name) = chosen.split_once('/').unwrap_or((chosen, "default"));
                *model = name.to_owned();
                *skin = if team_game && self.cv.cg_force_model.integer != 0 {
                    spec.split_once('/').map_or(skin_name, |(_, k)| k)
                } else {
                    skin_name
                }
                .to_owned();
            }
            if !self.scan_for_existing_client_info(&mut ci) {
                let low_memory = imp.memory_remaining() < 4000000;
                if low_memory
                    || (self.cv.cg_defer_players.integer != 0
                        && self.cv.cg_build_script.integer == 0
                        && !self.cg.loading)
                {
                    self.set_deferred_client_info(imp, client_num, &mut ci)?;
                    if low_memory {
                        imp.print("Memory is low.  Using deferred model.\n");
                        ci.deferred = false;
                    }
                } else {
                    self.load_client_info(imp, client_num, &mut ci)?;
                }
            }
            ci.info_valid = true;
        }
        self.cgs.clientinfo[client_num] = ci;
        Ok(())
    }

    /// `CG_ScanForExistingClientInfo`.
    fn scan_for_existing_client_info(&self, ci: &mut ClientInfo) -> bool {
        for c in self.cgs.clientinfo.iter().take(self.cgs.maxclients.max(0) as usize) {
            if c.info_valid
                && !c.deferred
                && (self.cgs.gametype < q3_bg::GT_TEAM || c.team == ci.team)
                && [
                    (&c.model_name, &ci.model_name),
                    (&c.skin_name, &ci.skin_name),
                    (&c.head_model_name, &ci.head_model_name),
                    (&c.head_skin_name, &ci.head_skin_name),
                    (&c.red_team, &ci.red_team),
                    (&c.blue_team, &ci.blue_team),
                ]
                .into_iter()
                .all(|(a, b)| a.eq_ignore_ascii_case(b))
            {
                ci.deferred = false;
                copy_client_info_model(c, ci);
                return true;
            }
        }
        false
    }

    /// `CG_SetDeferredClientInfo`.
    fn set_deferred_client_info(
        &mut self,
        imp: &mut dyn CgameImport,
        client: usize,
        ci: &mut ClientInfo,
    ) -> Q3Result<()> {
        let team_game = self.cgs.gametype >= q3_bg::GT_TEAM;
        let clients = self.cgs.clientinfo.iter().take(self.cgs.maxclients.max(0) as usize);
        let same_skin = |c: &ClientInfo| {
            !c.deferred && c.skin_name.eq_ignore_ascii_case(&ci.skin_name) && (!team_game || c.team == ci.team)
        };
        if clients
            .clone()
            .any(|c| c.info_valid && same_skin(c) && c.model_name.eq_ignore_ascii_case(&ci.model_name))
        {
            return self.load_client_info(imp, client, ci);
        }
        if let Some(other) = clients.filter(|c| c.info_valid).find(|c| !team_game || same_skin(c)) {
            ci.deferred = true;
            copy_client_info_model(other, ci);
            return Ok(());
        }
        if !team_game {
            imp.print("CG_SetDeferredClientInfo: no valid clients!\n");
        }
        self.load_client_info(imp, client, ci)
    }

    /// `CG_LoadClientInfo`.
    /// ioq3 fix: reset entities using the supplied client index even when loading temporary client info.
    fn load_client_info(&mut self, imp: &mut dyn CgameImport, client: usize, ci: &mut ClientInfo) -> Q3Result<()> {
        let team_game = self.cgs.gametype >= q3_bg::GT_TEAM;
        let (model, skin, head, head_skin) = (
            ci.model_name.clone(),
            ci.skin_name.clone(),
            ci.head_model_name.clone(),
            ci.head_skin_name.clone(),
        );
        let loaded = register_client_modelname(imp, ci, &model, &skin, &head, &head_skin, "", team_game)?;
        if !loaded {
            if self.cv.cg_build_script.integer != 0 {
                return Err(imp.error(&format!(
                    "CG_RegisterClientModelname( {model}, {skin}, {head}, {head_skin} ) failed"
                )));
            }
            let (fallback, skin, team) = if team_game {
                (
                    default_team_model(),
                    skin.as_str(),
                    if ci.team == q3_bg::TEAM_BLUE {
                        "Pagans"
                    } else {
                        "Stroggs"
                    },
                )
            } else {
                (default_model(), "default", "")
            };
            if !register_client_modelname(imp, ci, fallback, skin, fallback, skin, team, team_game)? {
                return Err(imp.error(&format!("DEFAULT_MODEL ({fallback}/{skin}) failed to register")));
            }
        }
        ci.new_anims = ci.torso_model != 0 && imp.r_lerp_tag(ci.torso_model, 0, 0, 1., "tag_flag").is_some();
        for (i, file) in PLAYER_SOUNDS.iter().enumerate() {
            let mut handle = 0;
            if loaded {
                handle = imp.s_register_sound(&format!("sound/player/{model}/{file}"), false)?;
            }
            if handle == 0 {
                let fallback = if team_game { default_team_model() } else { default_model() };
                handle = imp.s_register_sound(&format!("sound/player/{fallback}/{file}"), false)?;
            }
            ci.sounds[i] = handle;
        }
        ci.deferred = false;
        for i in 0..self.cg_entities.len() {
            let ent = &self.cg_entities[i].current_state;
            if ent.client_num == client as i32 && ent.e_type == q3_bg::ET_PLAYER {
                self.reset_player_entity(imp, i)?;
            }
        }
        Ok(())
    }

    /// `CG_CustomSound`.
    pub fn custom_sound(&self, imp: &mut dyn CgameImport, client_num: i32, sound_name: &str) -> Q3Result<i32> {
        let Some(file) = sound_name.strip_prefix('*') else {
            return imp.s_register_sound(sound_name, false);
        };
        let slot = PLAYER_SOUNDS
            .iter()
            .position(|&name| name == file)
            .ok_or_else(|| q3_common::error::ComError::drop(format!("Unknown custom sound: {sound_name}")))?;
        Ok(self
            .cgs
            .clientinfo
            .get(client_num as usize)
            .unwrap_or(&self.cgs.clientinfo[0])
            .sounds[slot])
    }

    /// `CG_LoadDeferredPlayers`: called each frame when a player is dead
    /// and the scoreboard is up so deferred players can be loaded.
    pub fn load_deferred_players(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        for i in 0..(self.cgs.maxclients.max(0) as usize).min(self.cgs.clientinfo.len()) {
            if self.cgs.clientinfo[i].info_valid && self.cgs.clientinfo[i].deferred {
                if imp.memory_remaining() < 4000000 {
                    imp.print("Memory is low.  Using deferred model.\n");
                    self.cgs.clientinfo[i].deferred = false;
                    continue;
                }
                let mut ci = self.cgs.clientinfo[i].clone();
                self.load_client_info(imp, i, &mut ci)?;
                self.cgs.clientinfo[i] = ci;
            }
        }
        Ok(())
    }
}

/// `CG_RegisterClientModelname`.
#[allow(clippy::too_many_arguments)]
fn register_client_modelname(
    imp: &mut dyn CgameImport,
    ci: &mut ClientInfo,
    model: &str,
    skin: &str,
    head_model: &str,
    head_skin: &str,
    team_name: &str,
    team_game: bool,
) -> Q3Result<bool> {
    for (name, slot) in [("lower", &mut ci.legs_model), ("upper", &mut ci.torso_model)] {
        for folder in ["", "characters/"] {
            let path = format!("models/players/{folder}{model}/{name}.md3");
            *slot = imp.r_register_model(&path)?;
            if *slot != 0 {
                break;
            }
            if !folder.is_empty() {
                imp.print(&format!("Failed to load model file {path}\n"));
                return Ok(false);
            }
        }
    }
    let head = if head_model.is_empty() { model } else { head_model };
    let mut path = if let Some(h) = head.strip_prefix('*') {
        format!("models/players/heads/{h}/{h}.md3")
    } else {
        format!("models/players/{head}/head.md3")
    };
    ci.head_model = imp.r_register_model(&path)?;
    if ci.head_model == 0 && !head.starts_with('*') {
        path = format!("models/players/heads/{head_model}/{head_model}.md3");
        ci.head_model = imp.r_register_model(&path)?;
    }
    if ci.head_model == 0 {
        imp.print(&format!("Failed to load model file {path}\n"));
        return Ok(false);
    }
    let suffix = if team_game {
        if ci.team == q3_bg::TEAM_BLUE { "blue" } else { "red" }
    } else {
        "default"
    };
    if !register_client_skin(imp, ci, model, skin, head, head_skin, suffix, team_game, team_name)? {
        let fallback = if ci.team == q3_bg::TEAM_BLUE {
            "Pagans/"
        } else {
            "Stroggs/"
        };
        if team_name.is_empty()
            || !register_client_skin(imp, ci, model, skin, head, head_skin, suffix, team_game, fallback)?
        {
            imp.print(&format!(
                "Failed to load skin file: {model} : {skin}, {head} : {head_skin}\n"
            ));
            return Ok(false);
        }
    }
    if !parse_animation_file(imp, &format!("models/players/{model}/animation.cfg"), ci)?
        && !parse_animation_file(imp, &format!("models/players/characters/{model}/animation.cfg"), ci)?
    {
        return Ok(false);
    }
    for ext in ["skin", "tga"] {
        if let Some(path) = find_client_head_file(imp, head, head_skin, "icon", ext, suffix, team_game, team_name)? {
            ci.model_icon = imp.r_register_shader_no_mip(&path)?;
            break;
        }
    }
    Ok(ci.model_icon != 0)
}

/// `CG_FileExists`.
fn file_exists(imp: &mut dyn CgameImport, path: &str) -> Q3Result<bool> {
    let (file, len) = imp.fs_fopen_file(path, q3_common::fs::FsMode::Read)?;
    if file != 0 {
        imp.fs_fclose_file(file);
    }
    Ok(len > 0)
}

/// `CG_FindClientModelFile`.
#[allow(clippy::too_many_arguments)]
fn find_client_model_file(
    imp: &mut dyn CgameImport,
    model: &str,
    skin: &str,
    base: &str,
    ext: &str,
    team: &str,
    team_game: bool,
    team_name: &str,
) -> Q3Result<Option<String>> {
    for folder in ["", "characters/"] {
        for prefix in [team_name, ""] {
            let path = format!("models/players/{folder}{model}/{prefix}{base}");
            let single = if team_game { team } else { skin };
            for path in [format!("{path}_{skin}_{team}.{ext}"), format!("{path}_{single}.{ext}")] {
                if file_exists(imp, &path)? {
                    return Ok(Some(path));
                }
            }
            if team_name.is_empty() {
                break;
            }
        }
    }
    Ok(None)
}

/// `CG_FindClientHeadFile`.
#[allow(clippy::too_many_arguments)]
fn find_client_head_file(
    imp: &mut dyn CgameImport,
    head: &str,
    skin: &str,
    base: &str,
    ext: &str,
    team: &str,
    team_game: bool,
    team_name: &str,
) -> Q3Result<Option<String>> {
    let heads_only = head.starts_with('*');
    let head = head.strip_prefix('*').unwrap_or(head);
    for folder in ["", "heads/"] {
        if heads_only && folder.is_empty() {
            continue;
        }
        for prefix in [team_name, ""] {
            let path = format!("models/players/{folder}{head}");
            let single = if team_game { team } else { skin };
            for path in [
                format!("{path}/{skin}/{prefix}{base}_{team}.{ext}"),
                format!("{path}/{prefix}{base}_{single}.{ext}"),
            ] {
                if file_exists(imp, &path)? {
                    return Ok(Some(path));
                }
            }
            if team_name.is_empty() {
                break;
            }
        }
    }
    Ok(None)
}

/// `CG_RegisterClientSkin`.
#[allow(clippy::too_many_arguments)]
fn register_client_skin(
    imp: &mut dyn CgameImport,
    ci: &mut ClientInfo,
    model: &str,
    skin: &str,
    head: &str,
    head_skin: &str,
    team: &str,
    team_game: bool,
    team_name: &str,
) -> Q3Result<bool> {
    for (base, slot) in [("lower", &mut ci.legs_skin), ("upper", &mut ci.torso_skin)] {
        if let Some(path) = find_client_model_file(imp, model, skin, base, "skin", team, team_game, team_name)? {
            *slot = imp.r_register_skin(&path)?;
        }
    }
    if let Some(path) = find_client_head_file(imp, head, head_skin, "head", "skin", team, team_game, team_name)? {
        ci.head_skin = imp.r_register_skin(&path)?;
    }
    Ok(ci.legs_skin != 0 && ci.torso_skin != 0 && ci.head_skin != 0)
}

/// `CG_ColorFromString`.
fn color_from_string(s: &str) -> Vec3 {
    let v = q3_shared::strings::atoi(s);
    if !(1..=7).contains(&v) {
        return Vec3([1.; 3]);
    }
    Vec3([((v >> 2) & 1) as f32, ((v >> 1) & 1) as f32, (v & 1) as f32])
}

/// `CG_CopyClientInfoModel`.
fn copy_client_info_model(media: &ClientInfo, ci: &mut ClientInfo) {
    ci.legs_model = media.legs_model;
    ci.torso_model = media.torso_model;
    ci.head_model = media.head_model;
    ci.legs_skin = media.legs_skin;
    ci.torso_skin = media.torso_skin;
    ci.head_skin = media.head_skin;
    ci.model_icon = media.model_icon;
    ci.animations = media.animations;
    ci.sounds = media.sounds;
    ci.footsteps = media.footsteps;
    ci.new_anims = media.new_anims;

    ci.gender = media.gender;
    ci.head_offset = media.head_offset;
}

/// `CG_ParseAnimationFile`.
/// ioq3 fix: close oversized files and terminate header parsing on empty tokens.
fn parse_animation_file(imp: &mut dyn CgameImport, path: &str, ci: &mut ClientInfo) -> Q3Result<bool> {
    use q3_shared::strings::{atof, atoi};
    let (file, len) = imp.fs_fopen_file(path, q3_common::fs::FsMode::Read)?;
    if file == 0 {
        return Ok(false);
    }
    if len <= 0 || len >= 19999 {
        imp.fs_fclose_file(file);
        if len >= 19999 {
            imp.print(&format!("File {path} too long\n"));
        }
        return Ok(false);
    }
    let mut bytes = vec![0; len as usize];
    let read = imp.fs_read(&mut bytes, file);
    imp.fs_fclose_file(file);
    let text = String::from_utf8_lossy(&bytes[..read?]);
    let mut parser = q3_shared::parse::Parser::new(path, text.split('\0').next().unwrap_or(""));
    ci.footsteps = FOOTSTEP_NORMAL;
    ci.gender = q3_bg::GENDER_MALE;
    ci.head_offset = Vec3::ZERO;
    ci.fixedlegs = false;
    ci.fixedtorso = false;
    let mut first = parser.parse();
    while !first.is_empty() && !first.as_bytes()[0].is_ascii_digit() {
        match first.to_ascii_lowercase().as_str() {
            "footsteps" => {
                let style = parser.parse();
                match style.to_ascii_lowercase().as_str() {
                    "default" | "normal" => ci.footsteps = FOOTSTEP_NORMAL,
                    "boot" => ci.footsteps = FOOTSTEP_BOOT,
                    "flesh" => ci.footsteps = FOOTSTEP_FLESH,
                    "mech" => ci.footsteps = FOOTSTEP_MECH,
                    "energy" => ci.footsteps = FOOTSTEP_ENERGY,
                    "" => break,
                    _ => imp.print(&format!("Bad footsteps parm in {path}: {style}\n")),
                }
            }
            "headoffset" => {
                for k in 0..3 {
                    let n = parser.parse();
                    if n.is_empty() {
                        break;
                    }
                    ci.head_offset[k] = atof(n);
                }
            }
            "sex" => {
                ci.gender = match parser.parse().as_bytes().first() {
                    Some(b'f' | b'F') => q3_bg::GENDER_FEMALE,
                    Some(b'n' | b'N') => q3_bg::GENDER_NEUTER,
                    None => break,
                    _ => q3_bg::GENDER_MALE,
                };
            }
            "fixedlegs" => ci.fixedlegs = true,
            "fixedtorso" => ci.fixedtorso = true,
            _ => imp.print(&format!("unknown token '{first}' in {path}\n")),
        }
        first = parser.parse();
    }
    let mut skip = 0;
    for i in 0..q3_bg::MAX_ANIMATIONS {
        let token = if i == 0 { first } else { parser.parse() };
        if token.is_empty() && (q3_bg::TORSO_GETFLAG..=q3_bg::TORSO_NEGATIVE).contains(&i) {
            ci.animations[i as usize] = q3_bg::Animation {
                reversed: 0,
                flipflop: 0,
                ..ci.animations[q3_bg::TORSO_GESTURE as usize]
            };
            continue;
        }
        let count = parser.parse();
        let loops = parser.parse();
        let rate = parser.parse();
        if token.is_empty() || count.is_empty() || loops.is_empty() || rate.is_empty() {
            imp.print(&format!("Error parsing animation file: {path}\n"));
            return Ok(false);
        }
        let mut frame = atoi(token);
        if i == q3_bg::LEGS_WALKCR {
            skip = frame - ci.animations[q3_bg::TORSO_GESTURE as usize].first_frame;
        }
        if (q3_bg::LEGS_WALKCR..q3_bg::TORSO_GETFLAG).contains(&i) {
            frame -= skip;
        }
        let n = atoi(count);
        let fps = atof(rate);
        let lerp = (1000. / if fps == 0. { 1. } else { fps }) as i32;
        ci.animations[i as usize] = q3_bg::Animation {
            first_frame: frame,
            num_frames: n.saturating_abs(),
            loop_frames: atoi(loops),
            frame_lerp: lerp,
            initial_lerp: lerp,
            reversed: i32::from(n < 0),
            flipflop: 0,
        };
    }
    for (to, from) in [
        (q3_bg::LEGS_BACKCR, q3_bg::LEGS_WALKCR),
        (q3_bg::LEGS_BACKWALK, q3_bg::LEGS_WALK),
    ] {
        let mut a = ci.animations[from as usize];
        a.reversed = 1;
        ci.animations[to as usize] = a;
    }
    for (id, first, count, loops, rate, reverse) in [
        (q3_bg::FLAG_RUN, 0, 16, 16, 15, 0),
        (q3_bg::FLAG_STAND, 16, 5, 0, 20, 0),
        (q3_bg::FLAG_STAND2RUN, 16, 5, 1, 15, 1),
    ] {
        ci.animations[id as usize] = q3_bg::Animation {
            first_frame: first,
            num_frames: count,
            loop_frames: loops,
            frame_lerp: 1000 / rate,
            initial_lerp: 1000 / rate,
            reversed: reverse,
            ..Default::default()
        };
    }
    Ok(true)
}

/// `CG_AddPainTwitch`.
fn add_pain_twitch(c: &CEntity, time: i32, angles: &mut Vec3) {
    let t = time - c.pe.pain_time;
    if t < PAIN_TWITCH_TIME {
        angles[2] += (1. - t as f32 / PAIN_TWITCH_TIME as f32) * if c.pe.pain_direction == 0 { -20. } else { 20. };
    }
}

/// `CG_SwingAngles`.
fn swing_angles(destination: f32, tolerance: f32, limit: f32, speed: f32, dt: i32, angle: &mut f32, active: &mut bool) {
    use q3_shared::math::{angle_normalize_360, angle_subtract};
    let delta = angle_subtract(destination, *angle);
    if delta.abs() > tolerance {
        *active = true;
    }
    if !*active {
        return;
    }
    let scale = if delta.abs() < tolerance * 0.5 {
        0.5
    } else if delta.abs() < tolerance {
        1.
    } else {
        2.
    };
    let step = dt as f32 * scale * speed;
    if step >= delta.abs() {
        *active = false;
        *angle = destination;
    } else {
        *angle += step * delta.signum();
    }
    *angle = q3_shared::math::angle_mod(*angle);
    let remaining = angle_subtract(destination, *angle);
    if remaining.abs() > limit {
        *angle = destination - remaining.signum() * (limit - 1.);
    }
    *angle = angle_normalize_360(*angle);
}

/// `CG_SetLerpFrameAnimation`.
fn set_lerp_frame_animation(
    imp: &mut dyn CgameImport,
    ci: &ClientInfo,
    lf: &mut LerpFrame,
    number: i32,
    debug: bool,
) -> Q3Result<()> {
    lf.animation_number = number;
    let index = number & !q3_bg::ANIM_TOGGLEBIT;
    let anim = *ci
        .animations
        .get(index as usize)
        .ok_or_else(|| imp.error(&format!("Bad animation number: {index}")))?;
    lf.animation = Some(anim);
    lf.animation_time = lf.frame_time + anim.initial_lerp;
    if debug {
        imp.print(&format!("Anim: {index}\n"));
    }
    Ok(())
}

/// `CG_ClearLerpFrame`.
fn clear_lerp_frame(
    imp: &mut dyn CgameImport,
    ci: &ClientInfo,
    lf: &mut LerpFrame,
    number: i32,
    time: i32,
    debug: bool,
) -> Q3Result<()> {
    lf.frame_time = time;
    lf.old_frame_time = time;
    set_lerp_frame_animation(imp, ci, lf, number, debug)?;
    lf.frame = lf.animation.unwrap().first_frame;
    lf.old_frame = lf.frame;
    Ok(())
}

/// `CG_RunLerpFrame`.
fn run_lerp_frame(
    imp: &mut dyn CgameImport,
    ci: &ClientInfo,
    lf: &mut LerpFrame,
    number: i32,
    time: i32,
    speed_scale: f32,
    debug: bool,
) -> Q3Result<()> {
    if lf.animation.is_none() || lf.animation_number != number {
        set_lerp_frame_animation(imp, ci, lf, number, debug)?;
    }
    let a = lf.animation.unwrap();
    if time >= lf.frame_time {
        lf.old_frame = lf.frame;
        lf.old_frame_time = lf.frame_time;
        if a.frame_lerp == 0 {
            return Ok(());
        }
        lf.frame_time = if time < lf.animation_time {
            lf.animation_time
        } else {
            lf.old_frame_time.saturating_add(a.frame_lerp)
        };
        let f = ((lf.frame_time - lf.animation_time) / a.frame_lerp) as f32 * speed_scale;
        let count = if a.flipflop != 0 {
            a.num_frames.saturating_mul(2)
        } else {
            a.num_frames
        };
        let loops = a.loop_frames;
        let mut index = f as i32;
        if index >= count {
            if loops > 0 {
                index = a.num_frames - loops + (index - count) % loops;
            } else {
                index = count - 1;
                lf.frame_time = time;
            }
        }
        let offset = if a.reversed != 0 {
            a.num_frames - 1 - index
        } else if a.flipflop != 0 && index >= a.num_frames {
            a.num_frames - 1 - index % a.num_frames
        } else {
            index
        };
        lf.frame = a.first_frame.saturating_add(offset);
        if time > lf.frame_time {
            lf.frame_time = time;
            if debug {
                imp.print("Clamp lf->frameTime\n");
            }
        }
    }
    if lf.frame_time > time.saturating_add(200) {
        lf.frame_time = time;
    }
    lf.old_frame_time = lf.old_frame_time.min(time);
    lf.backlerp = if lf.frame_time == lf.old_frame_time {
        0.
    } else {
        1. - (time - lf.old_frame_time) as f32 / (lf.frame_time - lf.old_frame_time) as f32
    };
    Ok(())
}
