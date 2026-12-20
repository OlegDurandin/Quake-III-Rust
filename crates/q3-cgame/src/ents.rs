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
            // A scaled tag (Ferrovane's first-person mounts are drawn larger
            // than life) scales the entity: let the renderer know, for its
            // lighting. Retail tags are unit length and never set it.
            if (tag.axis[0].length() - 1.).abs() > 0.01 {
                entity.non_normalized_axes = 1;
            }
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
        if c.current_state.solid == q3_shared::game::SOLID_BMODEL
            && let Some(mid) = self.cgs.inline_model_midpoints.get(c.current_state.modelindex as usize)
        {
            origin += *mid;
        }
        imp.s_update_entity_position(c.current_state.number, origin)
    }

    /// `CG_Beam`: also called as an event.
    pub fn beam(&mut self, imp: &mut dyn CgameImport, cent: usize) -> Q3Result<()> {
        let s = &self.cg_entities[cent].current_state;
        imp.r_add_ref_entity_to_scene(&RefEntity {
            re_type: q3_shared::tr_types::RT_BEAM,
            renderfx: q3_shared::tr_types::RF_NOSHADOW,
            origin: s.pos.tr_base,
            oldorigin: s.origin2,
            axis: q3_shared::math::AXIS_DEFAULT,
            ..Default::default()
        })
    }

    /// `CG_AdjustPositionForMover`.
    /// ioq3 fix: rotate both the passenger and the view around the moving brush origin.
    pub fn adjust_position_for_mover(
        &self,
        input: Vec3,
        angles: Vec3,
        mover: i32,
        from: i32,
        to: i32,
    ) -> Q3Result<(Vec3, Vec3)> {
        if !(1..q3_shared::ENTITYNUM_MAX_NORMAL).contains(&mover) {
            return Ok((input, angles));
        }
        let state = &self.cg_entities[mover as usize].current_state;
        if state.e_type != q3_bg::ET_MOVER {
            return Ok((input, angles));
        }
        let old = q3_bg::bg_evaluate_trajectory(&state.pos, from)?;
        let new = q3_bg::bg_evaluate_trajectory(&state.pos, to)?;
        let rotation =
            q3_bg::bg_evaluate_trajectory(&state.apos, to)? - q3_bg::bg_evaluate_trajectory(&state.apos, from)?;
        let org = input - old;
        let moved = rotate_point(org, transpose_matrix(create_rotation_matrix(rotation))) - org;
        Ok((input + ((new - old) + moved), angles + rotation))
    }

    /// `CG_InterpolateEntityPosition`.
    fn interpolate_entity_position(&mut self, imp: &mut dyn CgameImport, cent: usize) -> Q3Result<()> {
        let now = self.snap().server_time;
        let next = self
            .cg
            .next_snap
            .ok_or_else(|| imp.error("CG_InterpolateEntityPosition: cg.nextSnap == NULL"))?;
        let next = self.cg.active_snapshots[next].server_time;
        let c = &mut self.cg_entities[cent];
        let f = self.cg.frame_interpolation;
        let pos = q3_bg::bg_evaluate_trajectory(&c.current_state.pos, now)?;
        let target = q3_bg::bg_evaluate_trajectory(&c.next_state.pos, next)?;
        c.lerp_origin = pos + (target - pos) * f;
        let ang = q3_bg::bg_evaluate_trajectory(&c.current_state.apos, now)?;
        let target = q3_bg::bg_evaluate_trajectory(&c.next_state.apos, next)?;
        c.lerp_angles = Vec3(std::array::from_fn(|i| {
            q3_shared::math::lerp_angle(ang[i], target[i], f)
        }));
        Ok(())
    }

    /// `CG_CalcEntityLerpPositions`.
    fn calc_entity_lerp_positions(&mut self, imp: &mut dyn CgameImport, cent: usize) -> Q3Result<()> {
        use q3_shared::state::tr_type;
        let c = &mut self.cg_entities[cent];
        let client = c.current_state.number < q3_shared::MAX_CLIENTS as i32;
        if client && self.cv.cg_smooth_clients.integer == 0 {
            c.current_state.pos.tr_type = tr_type::INTERPOLATE;
            c.next_state.pos.tr_type = tr_type::INTERPOLATE;
        }
        if c.interpolate
            && (c.current_state.pos.tr_type == tr_type::INTERPOLATE
                || (client && c.current_state.pos.tr_type == tr_type::LINEAR_STOP))
        {
            return self.interpolate_entity_position(imp, cent);
        }
        let pos = q3_bg::bg_evaluate_trajectory(&c.current_state.pos, self.cg.time)?;
        let angles = q3_bg::bg_evaluate_trajectory(&c.current_state.apos, self.cg.time)?;
        let mover = c.current_state.ground_entity_num;
        let (pos, angles) = if cent == PREDICTED_ENTITY {
            (pos, angles)
        } else {
            self.adjust_position_for_mover(pos, angles, mover, self.snap().server_time, self.cg.time)?
        };
        self.cg_entities[cent].lerp_origin = pos;
        self.cg_entities[cent].lerp_angles = angles;
        Ok(())
    }

    /// `CG_EntityEffects`.
    /// ioq3 fix: normalize the packed RGB light channels before submission.
    /// Our fix: a loop sound whose file is missing (handle 0, as ioq3's
    /// `S_RegisterSound` gives for a default sound) is not played; C and
    /// ioq3 drop the game with "has length 0" (a player in lava with no
    /// `fry.wav`, in a game without the retail data).
    fn entity_effects(&mut self, imp: &mut dyn CgameImport, cent: usize) -> Q3Result<()> {
        self.set_entity_sound_position(imp, cent)?;
        let c = &self.cg_entities[cent];
        let s = &c.current_state;
        if s.loop_sound != 0
            && let Some(&sound) = self.cgs.game_sounds.get(s.loop_sound as usize)
            && sound != 0
        {
            if s.e_type == q3_bg::ET_SPEAKER {
                imp.s_add_real_looping_sound(s.number, c.lerp_origin, Vec3::ZERO, sound)?;
            } else {
                imp.s_add_looping_sound(s.number, c.lerp_origin, Vec3::ZERO, sound)?;
            }
        }
        if s.constant_light != 0 {
            let [r, g, b, intensity] = s.constant_light.to_le_bytes();
            imp.r_add_light_to_scene(
                c.lerp_origin,
                intensity as f32 * 4.,
                r as f32 / 255.,
                g as f32 / 255.,
                b as f32 / 255.,
            );
        }
        Ok(())
    }

    /// `CG_General`.
    fn general(&self, imp: &mut dyn CgameImport, cent: usize) -> Q3Result<()> {
        let c = &self.cg_entities[cent];
        let s = &c.current_state;
        if s.modelindex == 0 {
            return Ok(());
        }
        imp.r_add_ref_entity_to_scene(&RefEntity {
            h_model: self.cgs.game_models.get(s.modelindex as usize).copied().unwrap_or(0),
            frame: s.frame,
            oldframe: s.frame,
            axis: q3_shared::math::angles_to_axis(c.lerp_angles),
            origin: c.lerp_origin,
            oldorigin: c.lerp_origin,
            renderfx: if s.number == self.snap().ps.client_num {
                q3_shared::tr_types::RF_THIRD_PERSON
            } else {
                0
            },
            ..Default::default()
        })
    }

    /// `CG_Speaker`.
    fn speaker(&mut self, imp: &mut dyn CgameImport, cent: usize) -> Q3Result<()> {
        let c = &self.cg_entities[cent];
        let s = c.current_state;
        if s.client_num != 0 && self.cg.time >= c.misc_time {
            if let Some(&sound) = self.cgs.game_sounds.get(s.event_parm as usize) {
                imp.s_start_sound(None, s.number, CHAN_ITEM, sound)?;
            }
            self.cg_entities[cent].misc_time =
                ((self.cg.time + s.frame * 100) as f32 + (s.client_num * 100) as f32 * self.crandom()) as i32;
        }
        Ok(())
    }

    /// `CG_Item`.
    fn item(&mut self, imp: &mut dyn CgameImport, cent: usize) -> Q3Result<()> {
        use q3_bg::*;
        let s = self.cg_entities[cent].current_state;
        let mut origin = self.cg_entities[cent].lerp_origin;
        let time = self.cg.time;
        let i = s.modelindex as usize;
        if i >= q3_bg::num_items() {
            return Err(imp.error(&format!("Bad item index {} on entity", s.modelindex)));
        }
        if s.e_flags & EF_NODRAW != 0 || self.cg_entities[cent].misc_time == self.cg.time || i == 0 {
            return Ok(());
        }
        self.register_item_visuals(imp, i)?;
        if self.cv.cg_simple_items.integer != 0 && q3_bg::item_list()[i].gi_type != IT_TEAM {
            imp.r_add_ref_entity_to_scene(&RefEntity {
                re_type: q3_shared::tr_types::RT_SPRITE,
                origin,
                radius: 14.,
                custom_shader: self.cg_items[i].icon,
                shader_rgba: [255; 4],
                ..Default::default()
            })?;
            return Ok(());
        }
        let item = &q3_bg::item_list()[i];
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
        self.cg_entities[cent].lerp_origin = origin;
        self.cg_entities[cent].lerp_angles = Vec3([0., yaw, 0.]);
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
        // MISSIONPACK's CG_Item: a weapon's barrel on its tag_barrel, not
        // turning. Retail baseq3 leaves it out; Ferrovane's weapons have
        // moving parts the pickups would miss without it.
        if item.gi_type == IT_WEAPON && model.h_model != 0 && q3_bg::profile::ferrovane() {
            let barrel_model = self.cg_weapons[item.gi_tag as usize].barrel_model;
            if barrel_model != 0 {
                let mut barrel = RefEntity { h_model: barrel_model, renderfx: model.renderfx, ..Default::default() };
                self.position_entity_on_tag(imp, &mut barrel, &model, model.h_model, "tag_barrel");
                barrel.axis = model.axis;
                barrel.non_normalized_axes = model.non_normalized_axes;
                imp.r_add_ref_entity_to_scene(&barrel)?;
            }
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
        Ok(())
    }

    /// `CG_Portal`.
    fn portal(&self, imp: &mut dyn CgameImport, cent: usize) -> Q3Result<()> {
        let c = &self.cg_entities[cent];
        let s = &c.current_state;
        let origin = c.lerp_origin;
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
        Ok(())
    }

    /// `CG_Mover`.
    fn mover(&self, imp: &mut dyn CgameImport, cent: usize) -> Q3Result<()> {
        let c = &self.cg_entities[cent];
        let s = &c.current_state;
        let model = if s.solid == q3_shared::game::SOLID_BMODEL {
            self.cgs.inline_draw_model.get(s.modelindex as usize)
        } else {
            self.cgs.game_models.get(s.modelindex as usize)
        };
        let mut ent = RefEntity {
            h_model: model.copied().unwrap_or(0),
            origin: c.lerp_origin,
            oldorigin: c.lerp_origin,
            axis: q3_shared::math::angles_to_axis(c.lerp_angles),
            renderfx: q3_shared::tr_types::RF_NOSHADOW,
            skin_num: (self.cg.time >> 6) & 1,
            ..Default::default()
        };
        imp.r_add_ref_entity_to_scene(&ent)?;
        if s.modelindex2 != 0 {
            ent.h_model = self.cgs.game_models.get(s.modelindex2 as usize).copied().unwrap_or(0);
            ent.skin_num = 0;
            imp.r_add_ref_entity_to_scene(&ent)?;
        }
        Ok(())
    }

    /// `CG_TeamBase`.
    fn team_base(&self, imp: &mut dyn CgameImport, cent: usize) -> Q3Result<()> {
        if self.cgs.gametype == q3_bg::GT_CTF {
            let c = &self.cg_entities[cent];
            let m = &self.cgs.media;
            imp.r_add_ref_entity_to_scene(&RefEntity {
                h_model: match c.current_state.modelindex {
                    q3_bg::TEAM_RED => m.red_flag_base_model,
                    q3_bg::TEAM_BLUE => m.blue_flag_base_model,
                    _ => m.neutral_flag_base_model,
                },
                origin: c.lerp_origin,
                lighting_origin: c.lerp_origin,
                axis: q3_shared::math::angles_to_axis(c.current_state.angles),
                ..Default::default()
            })?;
        }
        Ok(())
    }

    /// `CG_Missile`.
    fn missile(&mut self, imp: &mut dyn CgameImport, cent: usize) -> Q3Result<()> {
        use q3_bg::*;
        let c = &mut self.cg_entities[cent];
        if !(0..WP_NUM_WEAPONS).contains(&c.current_state.weapon) {
            c.current_state.weapon = 0;
        }
        let s = c.current_state;
        let origin = c.lerp_origin;
        c.lerp_angles = s.angles;
        self.register_weapon(imp, s.weapon)?;
        self.run_missile_trail(imp, cent, s.weapon as usize)?;
        let w = &self.cg_weapons[s.weapon as usize];
        if w.missile_dlight != 0. {
            let [r, g, b] = w.missile_dlight_color.0;
            imp.r_add_light_to_scene(origin, w.missile_dlight, r, g, b);
        }
        if w.missile_sound != 0 {
            imp.s_add_looping_sound(
                s.number,
                origin,
                bg_evaluate_trajectory_delta(&s.pos, self.cg.time)?,
                w.missile_sound,
            )?;
        }
        let mut ent = RefEntity {
            origin,
            oldorigin: origin,
            ..Default::default()
        };
        if s.weapon == WP_PLASMAGUN {
            ent.re_type = q3_shared::tr_types::RT_SPRITE;
            ent.radius = 16.;
            ent.custom_shader = self.cgs.media.plasma_ball_shader;
            return imp.r_add_ref_entity_to_scene(&ent);
        }
        ent.skin_num = self.cg.client_frame & 1;
        ent.h_model = w.missile_model;
        ent.renderfx = w.missile_renderfx | q3_shared::tr_types::RF_NOSHADOW;
        let (forward, len) = s.pos.tr_delta.normalized();
        ent.axis[0] = if len == 0. { Vec3([0., 0., 1.]) } else { forward };
        q3_shared::math::rotate_around_direction(
            &mut ent.axis,
            if s.pos.tr_type == q3_shared::state::tr_type::STATIONARY {
                s.time
            } else {
                self.cg.time / 4
            } as f32,
        );
        self.add_ref_entity_with_powerups(imp, &mut ent, &s, TEAM_FREE)
    }

    /// `CG_Grapple`.
    fn grapple(&mut self, imp: &mut dyn CgameImport, cent: usize) -> Q3Result<()> {
        let c = &mut self.cg_entities[cent];
        if !(0..q3_bg::WP_NUM_WEAPONS).contains(&c.current_state.weapon) {
            c.current_state.weapon = 0;
        }
        let s = c.current_state;
        let origin = c.lerp_origin;
        c.lerp_angles = s.angles;
        self.grapple_trail(imp, cent, s.weapon as usize)?;
        let w = &self.cg_weapons[s.weapon as usize];
        let (forward, len) = s.pos.tr_delta.normalized();
        imp.r_add_ref_entity_to_scene(&RefEntity {
            origin,
            oldorigin: origin,
            h_model: w.missile_model,
            skin_num: self.cg.client_frame & 1,
            renderfx: w.missile_renderfx | q3_shared::tr_types::RF_NOSHADOW,
            axis: [
                if len == 0. { Vec3([0., 0., 1.]) } else { forward },
                Vec3::ZERO,
                Vec3::ZERO,
            ],
            ..Default::default()
        })
    }

    /// `CG_AddCEntity`.
    fn add_c_entity(&mut self, imp: &mut dyn CgameImport, cent: usize) -> Q3Result<()> {
        use q3_bg::*;
        let kind = self.cg_entities[cent].current_state.e_type;
        if kind >= ET_EVENTS {
            return Ok(());
        }
        self.calc_entity_lerp_positions(imp, cent)?;
        self.entity_effects(imp, cent)?;
        match kind {
            ET_INVISIBLE | ET_PUSH_TRIGGER | ET_TELEPORT_TRIGGER => Ok(()),
            ET_GENERAL => self.general(imp, cent),
            ET_PLAYER => self.player(imp, cent),
            ET_ITEM => self.item(imp, cent),
            ET_MISSILE => self.missile(imp, cent),
            ET_MOVER => self.mover(imp, cent),
            ET_BEAM => self.beam(imp, cent),
            ET_PORTAL => self.portal(imp, cent),
            ET_SPEAKER => self.speaker(imp, cent),
            ET_GRAPPLE => self.grapple(imp, cent),
            ET_TEAM => self.team_base(imp, cent),
            _ => Err(imp.error(&format!("Bad entity type: {kind}"))),
        }
    }

    /// `CG_AddPacketEntities`.
    pub fn add_packet_entities(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        let current = self.snap().server_time;
        self.cg.frame_interpolation = self.cg.next_snap.map_or(0., |i| {
            let dt = self.cg.active_snapshots[i].server_time - current;
            if dt == 0 {
                0.
            } else {
                (self.cg.time - current) as f32 / dt as f32
            }
        });
        self.cg.auto_angles = Vec3([0., (self.cg.time & 2047) as f32 * 360. / 2048., 0.]);
        self.cg.auto_axis = q3_shared::math::angles_to_axis(self.cg.auto_angles);
        self.cg.auto_angles_fast = Vec3([0., (self.cg.time & 1023) as f32 * 360. / 1024., 0.]);
        self.cg.auto_axis_fast = q3_shared::math::angles_to_axis(self.cg.auto_angles_fast);
        q3_bg::bg_player_state_to_entity_state(
            &mut self.cg.predicted_player_state,
            &mut self.cg_entities[PREDICTED_ENTITY].current_state,
            false,
        );
        self.add_c_entity(imp, PREDICTED_ENTITY)?;
        let local = self.snap().ps.client_num as usize;
        if local < q3_shared::MAX_CLIENTS {
            self.calc_entity_lerp_positions(imp, local)?;
        }
        for i in 0..self.snap().entities().len() {
            let index = self.snap().entities()[i].number as usize;
            if index < q3_shared::MAX_GENTITIES {
                self.add_c_entity(imp, index)?;
            }
        }
        Ok(())
    }
}

/// `CG_CreateRotationMatrix`. ioq3 fix: build the rotating mover basis.
fn create_rotation_matrix(angles: Vec3) -> q3_shared::math::Axis {
    q3_shared::math::angles_to_axis(angles)
}
/// `CG_TransposeMatrix`. ioq3 fix: transpose the mover rotation basis.
fn transpose_matrix(m: q3_shared::math::Axis) -> q3_shared::math::Axis {
    std::array::from_fn(|i| Vec3(std::array::from_fn(|j| m[j][i])))
}
/// `CG_RotatePoint`. ioq3 fix: rotate a point relative to the mover origin.
fn rotate_point(p: Vec3, m: q3_shared::math::Axis) -> Vec3 {
    Vec3(m.map(|axis| axis.dot(p)))
}
