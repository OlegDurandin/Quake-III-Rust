//! Player entities: client info, models, animation, powerups (port of
//! `code/cgame/cg_players.c`).

use q3_common::error::Q3Result;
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
        let c = &mut self.cg_entities[cent];
        let s = c.current_state;
        let Some(ci) = self.cgs.clientinfo.get(s.client_num as usize) else {
            return Ok(());
        };
        if !ci.info_valid || ci.legs_model == 0 {
            return Ok(());
        }
        let team = ci.team;
        let mut renderfx = q3_shared::tr_types::RF_LIGHTING_ORIGIN;
        if cent == PREDICTED_ENTITY {
            if !self.cg.rendering_third_person {
                renderfx |= q3_shared::tr_types::RF_THIRD_PERSON;
            } else if self.cv.cg_camera_mode.integer != 0 {
                return Ok(());
            }
        }
        use q3_shared::math::{Vec3, angle_normalize_180, angles_to_axis};
        let head_angles = c.lerp_angles;
        let moving = s.legs_anim & !q3_bg::ANIM_TOGGLEBIT != q3_bg::LEGS_IDLE
            || s.torso_anim & !q3_bg::ANIM_TOGGLEBIT != q3_bg::TORSO_STAND;
        c.pe.legs.yawing |= moving;
        c.pe.torso.yawing |= moving;
        c.pe.torso.pitching |= moving;
        let offset = if s.e_flags & q3_bg::EF_DEAD == 0 {
            [0., 22., 45., -22., 0., 22., -45., -22.]
                .get(s.angles2[1] as usize)
                .copied()
                .unwrap_or(0.)
        } else {
            0.
        };
        let dt = self.cg.frametime;
        let speed = self.cv.cg_swing_speed.value;
        swing(
            head_angles[1] + offset,
            40.,
            90.,
            speed,
            dt,
            &mut c.pe.legs.yaw_angle,
            &mut c.pe.legs.yawing,
        );
        swing(
            head_angles[1] + offset * 0.25,
            25.,
            90.,
            speed,
            dt,
            &mut c.pe.torso.yaw_angle,
            &mut c.pe.torso.yawing,
        );
        swing(
            angle_normalize_180(head_angles[0]) * 0.75,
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
        let axis = angles_to_axis(leg_angles);
        if ci.fixedlegs {
            leg_angles[1] = torso_angles[1];
        } else {
            leg_angles[0] += 0.05 * s.pos.tr_delta.dot(axis[0]);
            leg_angles[2] -= 0.05 * s.pos.tr_delta.dot(axis[1]);
        }
        if c.pe.pain_time != 0 {
            let t = ((self.cg.time - c.pe.pain_time) as f32 / PAIN_TWITCH_TIME as f32).clamp(0., 1.);
            torso_angles[2] += (1. - t) * if c.pe.pain_direction == 0 { -20. } else { 20. };
        }
        let mut legs = RefEntity {
            h_model: ci.legs_model,
            lighting_origin: c.lerp_origin,
            renderfx,
            custom_skin: ci.legs_skin,
            origin: c.lerp_origin,
            oldorigin: c.lerp_origin,
            axis: angles_to_axis(leg_angles),
            ..Default::default()
        };
        let mut torso = RefEntity {
            axis: angles_to_axis(torso_angles - leg_angles),
            h_model: ci.torso_model,
            lighting_origin: c.lerp_origin,
            renderfx,
            custom_skin: ci.torso_skin,
            ..Default::default()
        };
        let mut head = RefEntity {
            axis: angles_to_axis(head_angles - torso_angles),
            h_model: ci.head_model,
            lighting_origin: c.lerp_origin,
            renderfx,
            custom_skin: ci.head_skin,
            ..Default::default()
        };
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
            (&mut c.pe.legs, legs_animation, &mut legs),
            (&mut c.pe.torso, s.torso_anim, &mut torso),
        ] {
            if self.cv.cg_no_player_anims.integer == 0 {
                if self.cv.cg_anim_speed.integer == 0 {
                    lf.old_frame = 0;
                    lf.frame = 0;
                    lf.backlerp = 0.;
                } else {
                    animate_segment(ci, lf, number, self.cg.time, speed_scale);
                }
                re.oldframe = lf.old_frame;
                re.frame = lf.frame;
                re.backlerp = lf.backlerp;
            }
        }
        let origin = legs.origin;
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
                        leg_angles[1],
                        alpha,
                        alpha,
                        alpha,
                        1.,
                        false,
                        24.,
                        true,
                    )?;
                }
                for part in [&mut legs, &mut torso, &mut head] {
                    part.shadow_plane = hit.endpos[2] + 1.;
                    if self.cv.cg_shadows.integer == 3 {
                        part.renderfx |= q3_shared::tr_types::RF_SHADOW_PLANE;
                    }
                }
            }
        }
        if self.cv.cg_shadows.integer != 0 {
            self.player_splash(imp, origin)?;
        }
        self.add_ref_entity_with_powerups(imp, &mut legs, &s, team)?;
        self.position_rotated_entity_on_tag(imp, &mut torso, &legs, legs.h_model, "tag_torso");
        self.add_ref_entity_with_powerups(imp, &mut torso, &s, team)?;
        self.position_rotated_entity_on_tag(imp, &mut head, &torso, torso.h_model, "tag_head");
        self.add_ref_entity_with_powerups(imp, &mut head, &s, team)?;
        self.add_player_weapon(imp, &torso, None, cent, team)?;
        let m = &self.cgs.media;
        let mut overhead = 0;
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
                overhead = shader;
                break;
            }
        }
        if overhead == 0
            && self.cgs.gametype >= q3_bg::GT_TEAM
            && self.cv.cg_draw_friend.integer != 0
            && team == self.snap().ps.persistant[q3_bg::PERS_TEAM]
            && s.e_flags & q3_bg::EF_DEAD == 0
        {
            overhead = m.friend_shader;
        }
        if overhead != 0 {
            imp.r_add_ref_entity_to_scene(&RefEntity {
                re_type: q3_shared::tr_types::RT_SPRITE,
                origin: origin + Vec3([0., 0., 48.]),
                radius: 10.,
                custom_shader: overhead,
                renderfx,
                shader_rgba: [255; 4],
                ..Default::default()
            })?;
        }
        for (power, model, color) in [
            (q3_bg::PW_REDFLAG, m.red_flag_model, [1., 0.2, 0.2]),
            (q3_bg::PW_BLUEFLAG, m.blue_flag_model, [0.2, 0.2, 1.]),
            (q3_bg::PW_NEUTRALFLAG, m.neutral_flag_model, [1.; 3]),
        ] {
            if s.powerups & (1 << power) != 0 {
                imp.r_add_light_to_scene(origin, 200., color[0], color[1], color[2]);
                let pos = origin - angles_to_axis(Vec3([0., head_angles[1], 0.]))[0] * 16. + Vec3([0., 0., 16.]);
                imp.r_add_ref_entity_to_scene(&RefEntity {
                    origin: pos,
                    oldorigin: pos,
                    h_model: model,
                    axis: angles_to_axis(Vec3([0., head_angles[1] + 90., 0.])),
                    ..Default::default()
                })?;
            }
        }
        if s.powerups & (1 << q3_bg::PW_QUAD) != 0 {
            imp.r_add_light_to_scene(origin, 200., 0.2, 0.2, 1.);
        }
        if s.powerups & (1 << q3_bg::PW_FLIGHT) != 0 {
            imp.s_add_looping_sound(s.number, origin, Vec3::ZERO, m.flight_sound)?;
        }

        let c = &mut self.cg_entities[cent];
        if s.powerups & (1 << q3_bg::PW_HASTE) != 0
            && c.trail_time <= self.cg.time
            && matches!(s.legs_anim & !q3_bg::ANIM_TOGGLEBIT, q3_bg::LEGS_RUN | q3_bg::LEGS_BACK)
        {
            c.trail_time = (c.trail_time + 100).max(self.cg.time);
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
        Ok(())
    }

    fn player_splash(&self, imp: &mut dyn CgameImport, origin: q3_shared::math::Vec3) -> Q3Result<()> {
        use q3_shared::{
            math::Vec3,
            surfaceflags::{CONTENTS_SOLID, MASK_WATER},
            tr_types::PolyVert,
        };
        let feet = origin - Vec3([0., 0., 24.]);
        let head = origin + Vec3([0., 0., 32.]);
        if imp.cm_point_contents(feet, 0)? & MASK_WATER == 0
            || imp.cm_point_contents(head, 0)? & (MASK_WATER | CONTENTS_SOLID) != 0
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
    pub fn reset_player_entity(&mut self, _imp: &mut dyn CgameImport, cent: usize) -> Q3Result<()> {
        let c = &mut self.cg_entities[cent];
        c.pe = Default::default();
        c.error_time = -99999;
        c.extrapolated = false;
        c.lerp_origin = q3_bg::bg_evaluate_trajectory(&c.current_state.pos, self.cg.time)?;
        c.lerp_angles = q3_bg::bg_evaluate_trajectory(&c.current_state.apos, self.cg.time)?;
        c.raw_origin = c.lerp_origin;
        c.raw_angles = c.lerp_angles;
        c.pe.legs.yaw_angle = c.raw_angles[1];
        c.pe.torso.yaw_angle = c.raw_angles[1];
        c.pe.torso.pitch_angle = c.raw_angles[0];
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
        let base = ent.custom_shader;
        if mask & (1 << q3_bg::PW_INVIS) != 0 {
            ent.custom_shader = self.cgs.media.invis_shader;
            imp.r_add_ref_entity_to_scene(ent)?;
        } else {
            imp.r_add_ref_entity_to_scene(ent)?;
            for (powerup, shader) in [
                (
                    q3_bg::PW_QUAD,
                    if team == q3_bg::TEAM_RED {
                        self.cgs.media.red_quad_shader
                    } else {
                        self.cgs.media.quad_shader
                    },
                ),
                (
                    q3_bg::PW_REGEN,
                    if self.cg.time / 100 % 10 == 1 {
                        self.cgs.media.regen_shader
                    } else {
                        0
                    },
                ),
                (q3_bg::PW_BATTLESUIT, self.cgs.media.battle_suit_shader),
            ] {
                if mask & (1 << powerup) != 0 && shader != 0 {
                    ent.custom_shader = shader;
                    imp.r_add_ref_entity_to_scene(ent)?;
                }
            }
        }
        ent.custom_shader = base;
        Ok(())
    }

    /// `CG_NewClientInfo`.
    pub fn new_client_info(&mut self, imp: &mut dyn CgameImport, client_num: usize) -> Q3Result<()> {
        self.update_client_info(
            imp,
            client_num,
            !self.cg.loading && self.cv.cg_defer_players.integer != 0,
        )
    }

    fn update_client_info(&mut self, imp: &mut dyn CgameImport, client_num: usize, allow_defer: bool) -> Q3Result<()> {
        use q3_shared::info::value_for_key;
        let cfg = self.config_string(q3_bg::CS_PLAYERS + client_num);
        let mut ci = ClientInfo::default();
        if !cfg.is_empty() {
            ci.name = value_for_key(cfg, "n").to_owned();
            let color = |key| {
                let v = q3_shared::strings::atoi(value_for_key(cfg, key));
                let bits = if (1..=7).contains(&v) { v } else { 7 };
                q3_shared::math::Vec3([((bits >> 2) & 1) as f32, ((bits >> 1) & 1) as f32, (bits & 1) as f32])
            };
            ci.color1 = color("c1");
            ci.color2 = color("c2");
            ci.team = q3_shared::strings::atoi(value_for_key(cfg, "t"));
            let forced = if self.cv.cg_force_model.integer != 0 {
                imp.cvar_variable_string("model")
            } else {
                String::new()
            };
            let spec = if forced.is_empty() {
                value_for_key(cfg, "model")
            } else {
                &forced
            };
            let head_spec = if forced.is_empty() {
                value_for_key(cfg, "hmodel")
            } else {
                ""
            };
            ci.bot_skill = q3_shared::strings::atoi(value_for_key(cfg, "skill"));
            ci.handicap = q3_shared::strings::atoi(value_for_key(cfg, "hc"));
            ci.wins = q3_shared::strings::atoi(value_for_key(cfg, "w"));
            ci.losses = q3_shared::strings::atoi(value_for_key(cfg, "l"));
            let (model, skin) = spec.split_once('/').unwrap_or((spec, "default"));
            let team_game = self.cgs.gametype >= q3_bg::GT_TEAM;
            let team_skin = if ci.team == q3_bg::TEAM_BLUE { "blue" } else { "red" };
            let skin = if team_game { team_skin } else { skin };
            let (head, head_skin) = if head_spec.is_empty() {
                (model, skin)
            } else {
                head_spec.split_once('/').unwrap_or((head_spec, skin))
            };
            let head_skin = if team_game { team_skin } else { head_skin };
            let compatible =
                |c: &&ClientInfo| c.info_valid && !c.deferred && c.legs_model != 0 && (!team_game || c.team == ci.team);
            let exact = self.cgs.clientinfo.iter().filter(compatible).find(|c| {
                c.model_name.eq_ignore_ascii_case(model)
                    && c.skin_name.eq_ignore_ascii_case(skin)
                    && c.head_model_name.eq_ignore_ascii_case(head)
                    && c.head_skin_name.eq_ignore_ascii_case(head_skin)
            });
            let placeholder = allow_defer
                .then(|| self.cgs.clientinfo.iter().find(compatible))
                .flatten();
            if let Some(media) = exact.or(placeholder) {
                ci.info_valid = true;
                ci.deferred = exact.is_none();
                ci.model_name = media.model_name.clone();
                ci.skin_name = media.skin_name.clone();
                ci.head_model_name = media.head_model_name.clone();
                ci.head_skin_name = media.head_skin_name.clone();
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
                ci.fixedlegs = media.fixedlegs;
                ci.fixedtorso = media.fixedtorso;
                ci.gender = media.gender;
                ci.head_offset = media.head_offset;
                self.cgs.clientinfo[client_num] = ci;
                return Ok(());
            }
            for (model, skin) in [(model, skin), ("sarge", "default")] {
                if model.is_empty() {
                    continue;
                }
                let skin = if self.cgs.gametype >= q3_bg::GT_TEAM {
                    if ci.team == q3_bg::TEAM_BLUE { "blue" } else { "red" }
                } else {
                    skin
                };
                let mut dir = format!("models/players/{model}");
                ci.legs_model = imp.r_register_model(&format!("{dir}/lower.md3"))?;
                if ci.legs_model == 0 {
                    dir = format!("models/players/characters/{model}");
                    ci.legs_model = imp.r_register_model(&format!("{dir}/lower.md3"))?;
                }
                ci.torso_model = imp.r_register_model(&format!("{dir}/upper.md3"))?;

                let separate = if head_spec.is_empty() { model } else { head_spec };
                let (head, head_skin) = separate.split_once('/').unwrap_or((separate, skin));
                let head_skin = if self.cgs.gametype >= q3_bg::GT_TEAM {
                    skin
                } else {
                    head_skin
                };
                let mut head_dir = if let Some(name) = head.strip_prefix('*') {
                    format!("models/players/heads/{name}")
                } else {
                    format!("models/players/{head}")
                };
                let mut head_path = if head.starts_with('*') {
                    format!("{head_dir}/{}.md3", head.trim_start_matches('*'))
                } else {
                    format!("{head_dir}/head.md3")
                };
                ci.head_model = imp.r_register_model(&head_path)?;
                if ci.head_model == 0 {
                    head_dir = dir.clone();
                    head_path = format!("{dir}/head.md3");
                    ci.head_model = imp.r_register_model(&head_path)?;
                }

                if ci.legs_model == 0 || ci.torso_model == 0 || ci.head_model == 0 {
                    continue;
                }
                ci.legs_skin = imp.r_register_skin(&format!("{dir}/lower_{skin}.skin"))?;
                ci.torso_skin = imp.r_register_skin(&format!("{dir}/upper_{skin}.skin"))?;
                ci.head_skin = imp.r_register_skin(&format!("{head_dir}/head_{head_skin}.skin"))?;
                if ci.head_skin == 0 {
                    ci.head_skin = imp.r_register_skin(&format!("{head_dir}/{head_skin}/head_{skin}.skin"))?;
                }
                ci.head_model_name = head.to_owned();
                ci.head_skin_name = head_skin.to_owned();
                if ci.legs_skin == 0 || ci.torso_skin == 0 || ci.head_skin == 0 {
                    continue;
                }
                let (file, len) = imp.fs_fopen_file(&format!("{dir}/animation.cfg"), q3_common::fs::FsMode::Read)?;
                if file != 0 {
                    let mut bytes = vec![0; len.clamp(0, 32000) as usize];
                    let read = imp.fs_read(&mut bytes, file);
                    imp.fs_fclose_file(file);
                    let count = read?;
                    let mut idx = 0;
                    let mut skip = 0;
                    for line in String::from_utf8_lossy(&bytes[..count]).lines() {
                        let words = line
                            .split("//")
                            .next()
                            .unwrap_or("")
                            .split_whitespace()
                            .collect::<Vec<_>>();
                        match words.as_slice() {
                            ["headoffset", x, y, z, ..] => {
                                ci.head_offset = q3_shared::math::Vec3([
                                    x.parse().unwrap_or(0.),
                                    y.parse().unwrap_or(0.),
                                    z.parse().unwrap_or(0.),
                                ])
                            }
                            ["sex", sex, ..] => {
                                ci.gender = match *sex {
                                    "f" => q3_bg::GENDER_FEMALE,
                                    "n" => q3_bg::GENDER_NEUTER,
                                    _ => q3_bg::GENDER_MALE,
                                }
                            }
                            ["footsteps", kind, ..] => {
                                ci.footsteps = match *kind {
                                    "boot" => FOOTSTEP_BOOT,
                                    "flesh" => FOOTSTEP_FLESH,
                                    "mech" => FOOTSTEP_MECH,
                                    "energy" => FOOTSTEP_ENERGY,
                                    _ => FOOTSTEP_NORMAL,
                                }
                            }
                            ["fixedlegs", ..] => ci.fixedlegs = true,
                            ["fixedtorso", ..] => ci.fixedtorso = true,
                            _ => {}
                        }
                        let mut fields = words.into_iter();
                        let (Some(first), Some(frames), Some(loops), Some(fps)) =
                            (fields.next(), fields.next(), fields.next(), fields.next())
                        else {
                            continue;
                        };
                        let (Ok(first), Ok(frames), Ok(loops), Ok(fps)) = (
                            first.parse::<i32>(),
                            frames.parse::<i32>(),
                            loops.parse::<i32>(),
                            fps.parse::<f32>(),
                        ) else {
                            continue;
                        };
                        if idx == q3_bg::MAX_ANIMATIONS as usize {
                            break;
                        }
                        if idx == q3_bg::LEGS_WALKCR as usize {
                            skip = first - ci.animations[q3_bg::TORSO_GESTURE as usize].first_frame;
                        }
                        ci.animations[idx] = q3_bg::Animation {
                            first_frame: if idx < q3_bg::TORSO_GETFLAG as usize {
                                first - skip
                            } else {
                                first
                            },
                            num_frames: frames.saturating_abs(),
                            loop_frames: loops,
                            frame_lerp: (1000. / fps.max(1.)) as i32,
                            initial_lerp: (1000. / fps.max(1.)) as i32,
                            reversed: i32::from(frames < 0),
                            ..Default::default()
                        };
                        idx += 1;
                    }
                }
                for idx in q3_bg::TORSO_GETFLAG as usize..=q3_bg::TORSO_NEGATIVE as usize {
                    if ci.animations[idx].num_frames == 0 {
                        ci.animations[idx] = q3_bg::Animation {
                            reversed: 0,
                            flipflop: 0,
                            ..ci.animations[q3_bg::TORSO_GESTURE as usize]
                        };
                    }
                }
                for (to, from) in [
                    (q3_bg::LEGS_BACKCR, q3_bg::LEGS_WALKCR),
                    (q3_bg::LEGS_BACKWALK, q3_bg::LEGS_WALK),
                ] {
                    let mut a = ci.animations[from as usize];
                    a.reversed = 1;
                    ci.animations[to as usize] = a;
                }
                ci.model_icon = imp.r_register_shader_no_mip(&format!("{head_dir}/icon_{head_skin}.tga"))?;
                ci.model_name = model.to_owned();
                ci.skin_name = skin.to_owned();
                break;
            }
            for (slot, file) in PLAYER_SOUNDS.iter().enumerate() {
                let mut sound = 0;
                if !ci.model_name.is_empty() && ci.model_name != "sarge" {
                    sound = imp.s_register_sound(&format!("sound/player/{}/{file}", ci.model_name), false)?;
                }
                if sound == 0 {
                    sound = imp.s_register_sound(&format!("sound/player/sarge/{file}"), false)?;
                }
                ci.sounds[slot] = sound;
            }
            ci.info_valid = true;
        }
        self.cgs.clientinfo[client_num] = ci;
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
        for i in 0..self.cgs.clientinfo.len() {
            if self.cgs.clientinfo[i].info_valid && self.cgs.clientinfo[i].deferred {
                self.update_client_info(imp, i, false)?;
            }
        }
        Ok(())
    }
}

/// Rotate a body segment toward its target with the tolerances of CG_SwingAngles.
fn swing(destination: f32, tolerance: f32, limit: f32, speed: f32, dt: i32, angle: &mut f32, active: &mut bool) {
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
    let remaining = angle_subtract(destination, *angle);
    if remaining.abs() > limit {
        *angle = destination - remaining.signum() * (limit - 1.);
    }
    *angle = angle_normalize_360(*angle);
}

fn animate_segment(ci: &ClientInfo, lf: &mut LerpFrame, number: i32, time: i32, speed_scale: f32) {
    let Some(a) = ci
        .animations
        .get((number & !q3_bg::ANIM_TOGGLEBIT) as usize)
        .filter(|a| a.num_frames > 0 && a.frame_lerp > 0)
    else {
        return;
    };
    if lf.animation.is_none() || lf.animation_number != number {
        lf.animation = Some(*a);
        lf.animation_number = number;
        lf.animation_time = lf.frame_time.saturating_add(a.initial_lerp);
    }
    if time >= lf.frame_time {
        lf.old_frame = lf.frame;
        lf.old_frame_time = lf.frame_time;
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
        let loops = a.loop_frames.clamp(0, a.num_frames);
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
        lf.frame_time = lf.frame_time.max(time);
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
}
