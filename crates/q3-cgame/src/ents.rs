//! Present snapshot entities, happens every single frame (port of
//! `code/cgame/cg_ents.c`).

use q3_common::error::Q3Result;
use q3_shared::math::Vec3;
use q3_shared::tr_types::RefEntity;

use crate::CgameImport;
use crate::local::*;

impl Cg {
    /// `CG_PositionEntityOnTag`: modifies the entity's position and axis by
    /// the given tag location.
    pub fn position_entity_on_tag(
        &self,
        imp: &mut dyn CgameImport,
        entity: &mut RefEntity,
        parent: &RefEntity,
        parent_model: i32,
        tag_name: &str,
    ) {
        if let Some(tag) = imp.r_lerp_tag(
            parent_model,
            parent.oldframe,
            parent.frame,
            1. - parent.backlerp,
            tag_name,
        ) {
            let rotate = |v: Vec3| parent.axis[0] * v[0] + parent.axis[1] * v[1] + parent.axis[2] * v[2];
            entity.origin = parent.origin + rotate(tag.origin);
            entity.oldorigin = entity.origin;
            entity.axis = tag.axis.map(rotate);
        }
    }

    /// `CG_PositionRotatedEntityOnTag`: modifies the entity's position and
    /// axis by the given tag location.
    pub fn position_rotated_entity_on_tag(
        &self,
        imp: &mut dyn CgameImport,
        entity: &mut RefEntity,
        parent: &RefEntity,
        parent_model: i32,
        tag_name: &str,
    ) {
        let local = entity.axis;
        self.position_entity_on_tag(imp, entity, parent, parent_model, tag_name);
        let tag = entity.axis;
        entity.axis = local.map(|v| tag[0] * v[0] + tag[1] * v[1] + tag[2] * v[2]);
    }

    /// `CG_SetEntitySoundPosition`: also called by event processing code.
    pub fn set_entity_sound_position(&mut self, imp: &mut dyn CgameImport, cent: usize) -> Q3Result<()> {
        let c = &self.cg_entities[cent];
        let mut origin = c.lerp_origin;
        if c.current_state.solid == q3_shared::game::SOLID_BMODEL {
            if let Some(mid) = self.cgs.inline_model_midpoints.get(c.current_state.modelindex as usize) {
                origin += *mid;
            }
        }
        imp.s_update_entity_position(c.current_state.number, origin)
    }

    /// `CG_Beam`: also called as an event.
    pub fn beam(&mut self, imp: &mut dyn CgameImport, cent: usize) -> Q3Result<()> {
        let s = &self.cg_entities[cent].current_state;
        imp.r_add_ref_entity_to_scene(&RefEntity {
            re_type: q3_shared::tr_types::RT_BEAM,
            origin: s.pos.tr_base,
            oldorigin: s.origin2,
            axis: q3_shared::math::AXIS_DEFAULT,
            ..Default::default()
        })
    }

    /// `CG_AdjustPositionForMover`: also called by client movement
    /// prediction code.
    pub fn adjust_position_for_mover(
        &self,
        _imp: &mut dyn CgameImport,
        input: Vec3,
        mover_num: i32,
        from_time: i32,
        to_time: i32,
    ) -> Q3Result<Vec3> {
        let Some(c) = self
            .cg_entities
            .get(mover_num as usize)
            .filter(|c| c.current_valid && c.current_state.e_type == q3_bg::ET_MOVER)
        else {
            return Ok(input);
        };
        let tr = &c.current_state.pos;
        Ok(input + (q3_bg::bg_evaluate_trajectory(tr, to_time)? - q3_bg::bg_evaluate_trajectory(tr, from_time)?))
    }

    /// `CG_AddPacketEntities`.
    pub fn add_packet_entities(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        use q3_bg::*;
        let current = self.snap().server_time;
        let next = self.cg.next_snap.map(|i| self.cg.active_snapshots[i].server_time);
        let count = self.snap().entities().len();
        for j in 0..count {
            let s = self.snap().entities()[j];
            let Some(c) = self.cg_entities.get(s.number as usize) else {
                continue;
            };
            let time = self.cg.time;
            use q3_shared::state::tr_type;
            let is_client = (s.number as usize) < q3_shared::MAX_CLIENTS;
            let mut pos = s.pos;
            let mut next_pos = c.next_state.pos;
            if is_client && self.cv.cg_smooth_clients.integer == 0 {
                pos.tr_type = tr_type::INTERPOLATE;
                next_pos.tr_type = tr_type::INTERPOLATE;
            }
            let interpolated = c.interpolate
                && (pos.tr_type == tr_type::INTERPOLATE || (is_client && pos.tr_type == tr_type::LINEAR_STOP));
            let eval = if interpolated { current } else { time };
            let mut origin = bg_evaluate_trajectory(&pos, eval)?;
            let mut angles = bg_evaluate_trajectory(&s.apos, eval)?;
            if let Some(t) = next.filter(|_| interpolated) {
                let f = self.cg.frame_interpolation;
                origin += (bg_evaluate_trajectory(&next_pos, t)? - origin) * f;
                let target = bg_evaluate_trajectory(&c.next_state.apos, t)?;
                for k in 0..3 {
                    angles[k] = q3_shared::math::lerp_angle(angles[k], target[k], f);
                }
            }
            if !interpolated {
                origin = self.adjust_position_for_mover(imp, origin, s.ground_entity_num, current, time)?;
            }
            let c = &mut self.cg_entities[s.number as usize];
            c.lerp_origin = origin;
            c.lerp_angles = angles;
            self.set_entity_sound_position(imp, s.number as usize)?;
            if let Some(&sound) = self.cgs.game_sounds.get(s.loop_sound as usize).filter(|&&h| h != 0) {
                imp.s_add_looping_sound(s.number, origin, Vec3::ZERO, sound)?;
            }
            if s.constant_light != 0 {
                let [r, g, b, intensity] = s.constant_light.to_le_bytes();
                imp.r_add_light_to_scene(
                    origin,
                    intensity as f32 * 4.,
                    r as f32 / 255.,
                    g as f32 / 255.,
                    b as f32 / 255.,
                );
            }
            if s.e_flags & EF_NODRAW != 0 {
                continue;
            }
            let model = match s.e_type {
                ET_PLAYER => {
                    if s.number != self.cg.predicted_player_state.client_num {
                        self.player(imp, s.number as usize)?;
                    }
                    continue;
                }
                ET_ITEM => {
                    let i = s.modelindex as usize;
                    if self.cg_entities[s.number as usize].misc_time == self.cg.time || i == 0 || i >= BG_NUM_ITEMS {
                        continue;
                    }
                    self.register_item_visuals(imp, i)?;
                    if self.cv.cg_simple_items.integer != 0 && BG_ITEMLIST[i].gi_type != IT_TEAM {
                        imp.r_add_ref_entity_to_scene(&RefEntity {
                            re_type: q3_shared::tr_types::RT_SPRITE,
                            origin,
                            radius: 14.,
                            custom_shader: self.cg_items[i].icon,
                            shader_rgba: [255; 4],
                            ..Default::default()
                        })?;
                        continue;
                    }
                    let item = &BG_ITEMLIST[i];
                    let period = if item.gi_type == IT_HEALTH { 1024 } else { 2048 };
                    let yaw = (time & (period - 1)) as f32 * 360. / period as f32;
                    let axis = q3_shared::math::angles_to_axis(Vec3([0., yaw, 0.]));
                    origin[2] += 4. + ((time as f32 + 1000.) * (0.005 + s.number as f32 * 0.00001)).cos() * 4.;
                    let mut size = self.cg_entities[s.number as usize]
                        .item_respawn_time
                        .map_or(1., |start| {
                            ((time - start) as f32 / ITEM_SCALEUP_TIME as f32).clamp(0., 1.)
                        });
                    let respawn_scale = size;
                    if item.gi_type == IT_WEAPON {
                        self.register_weapon(imp, item.gi_tag)?;
                        let mid = self.cg_weapons[item.gi_tag as usize].weapon_midpoint;
                        origin -= axis[0] * mid[0] + axis[1] * mid[1] + axis[2] * mid[2];
                        origin[2] += 8.;
                        size *= 1.5;
                    }
                    let model = RefEntity {
                        origin,
                        oldorigin: origin,
                        h_model: self.cg_items[i].models[0],
                        renderfx: if matches!(item.gi_type, IT_WEAPON | IT_ARMOR) {
                            q3_shared::tr_types::RF_MINLIGHT
                        } else {
                            0
                        },
                        axis: axis.map(|v| v * size),
                        non_normalized_axes: i32::from(size != 1.),
                        ..Default::default()
                    };
                    if model.h_model != 0 {
                        imp.r_add_ref_entity_to_scene(&model)?;
                    }
                    if self.cv.cg_simple_items.integer == 0
                        && matches!(item.gi_type, IT_HEALTH | IT_POWERUP)
                        && self.cg_items[i].models[1] != 0
                    {
                        let spin = if item.gi_type == IT_POWERUP {
                            origin[2] += 12.;
                            (time & 1023) as f32 * -360. / 1024.
                        } else {
                            0.
                        };
                        imp.r_add_ref_entity_to_scene(&RefEntity {
                            origin,
                            oldorigin: origin,
                            h_model: self.cg_items[i].models[1],
                            axis: q3_shared::math::angles_to_axis(Vec3([0., spin, 0.])).map(|v| v * respawn_scale),
                            non_normalized_axes: i32::from(respawn_scale != 1.),
                            ..Default::default()
                        })?;
                    }
                    continue;
                }
                ET_GENERAL | ET_MOVER => if s.solid == q3_shared::game::SOLID_BMODEL {
                    self.cgs.inline_draw_model.get(s.modelindex as usize)
                } else {
                    self.cgs.game_models.get(s.modelindex as usize)
                }
                .copied()
                .unwrap_or(0),
                ET_PORTAL => {
                    let forward = q3_shared::math::byte_to_dir(s.event_parm);
                    let left = -q3_shared::math::perpendicular_vector(forward);
                    imp.r_add_ref_entity_to_scene(&RefEntity {
                        re_type: q3_shared::tr_types::RT_PORTALSURFACE,
                        origin,
                        oldorigin: s.origin2,
                        axis: [forward, left, forward.cross(left)],
                        oldframe: s.powerups,
                        frame: s.frame,
                        skin_num: s.client_num * 360 / 256,
                        ..Default::default()
                    })?;
                    continue;
                }
                ET_BEAM => {
                    self.beam(imp, s.number as usize)?;
                    continue;
                }
                ET_GRAPPLE => {
                    self.grapple_trail(imp, s.number as usize, s.weapon as usize)?;
                    self.register_weapon(imp, s.weapon)?;
                    self.cg_weapons.get(s.weapon as usize).map_or(0, |w| w.missile_model)
                }
                ET_SPEAKER => {
                    let i = s.number as usize;
                    if s.client_num != 0 && time >= self.cg_entities[i].misc_time {
                        if let Some(&sound) = self.cgs.game_sounds.get(s.event_parm as usize) {
                            imp.s_start_sound(None, s.number, CHAN_ITEM, sound)?;
                        }
                        self.cg_entities[i].misc_time =
                            time + s.frame * 100 + (s.client_num as f32 * 100. * self.crandom()) as i32;
                    }
                    continue;
                }
                ET_MISSILE => {
                    self.run_missile_trail(imp, s.number as usize, s.weapon as usize)?;
                    self.register_weapon(imp, s.weapon)?;
                    let Some(w) = self.cg_weapons.get(s.weapon as usize) else {
                        continue;
                    };
                    if w.missile_sound != 0 {
                        imp.s_add_looping_sound(
                            s.number,
                            origin,
                            bg_evaluate_trajectory_delta(&s.pos, time)?,
                            w.missile_sound,
                        )?;
                    }
                    if s.weapon == WP_ROCKET_LAUNCHER {
                        imp.r_add_light_to_scene(origin, 200., 1., 0.75, 0.);
                    }
                    if s.weapon == WP_PLASMAGUN {
                        imp.r_add_ref_entity_to_scene(&RefEntity {
                            re_type: q3_shared::tr_types::RT_SPRITE,
                            origin,
                            radius: 16.,
                            custom_shader: self.cgs.media.plasma_ball_shader,
                            shader_rgba: [255; 4],
                            ..Default::default()
                        })?;
                        continue;
                    }
                    angles = q3_shared::math::vec_to_angles(s.pos.tr_delta);
                    angles[2] = time as f32 * 0.25;
                    w.missile_model
                }
                _ => continue,
            };
            if model != 0 {
                let mover = s.e_type == ET_MOVER;
                let ent = RefEntity {
                    h_model: model,
                    origin,
                    oldorigin: origin,
                    axis: q3_shared::math::angles_to_axis(angles),
                    frame: s.frame,
                    oldframe: s.frame,
                    skin_num: if mover { (time >> 6) & 1 } else { 0 },
                    renderfx: if mover { q3_shared::tr_types::RF_NOSHADOW } else { 0 },
                    ..Default::default()
                };
                imp.r_add_ref_entity_to_scene(&ent)?;
                if mover
                    && s.modelindex2 != 0
                    && let Some(&secondary) = self.cgs.game_models.get(s.modelindex2 as usize).filter(|&&m| m != 0)
                {
                    imp.r_add_ref_entity_to_scene(&RefEntity {
                        h_model: secondary,
                        skin_num: 0,
                        ..ent
                    })?;
                }
            }
        }
        Ok(())
    }
}
