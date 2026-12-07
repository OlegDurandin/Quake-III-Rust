//! These functions generate localentities, usually as a result of event
//! processing (port of `code/cgame/cg_effects.c`, retail: no
//! `MISSIONPACK`).

use q3_common::error::Q3Result;
use q3_shared::math::Vec3;

use crate::CgameImport;
use crate::local::*;

impl Cg {
    /// `CG_BubbleTrail`: bullets shot underwater.
    pub fn bubble_trail(
        &mut self,
        _imp: &mut dyn CgameImport,
        start: Vec3,
        end: Vec3,
        spacing: f32,
    ) -> Q3Result<()> {
        if self.cv.cg_no_projectile_trail.integer != 0 || spacing < 1. {
            return Ok(());
        }
        let (dir, len) = (end - start).normalized();
        let mut distance = self.rand() % spacing as i32;
        let mut position = start + dir * distance as f32;
        let step = dir * spacing;
        while (distance as f32) < len {
            let i = self.alloc_local_entity();
            let end_time = ((self.cg.time + 1000) as f32 + self.random() * 250.) as i32;
            let velocity = Vec3([
                self.crandom() * 5.,
                self.crandom() * 5.,
                self.crandom() * 5. + 6.,
            ]);
            let e = &mut self.local_ents.ents[i];
            e.le_flags = LEF_PUFF_DONT_SCALE;
            e.le_type = LE_MOVE_SCALE_FADE;
            e.start_time = self.cg.time;
            e.end_time = end_time;
            e.life_rate = 1. / (end_time - self.cg.time) as f32;
            e.ref_entity.re_type = q3_shared::tr_types::RT_SPRITE;
            e.ref_entity.radius = 3.;
            e.ref_entity.shader_time = self.cg.time as f32 / 1000.;
            e.ref_entity.shader_rgba = [255; 4];
            e.ref_entity.custom_shader = self.cgs.media.water_bubble_shader;
            e.color[3] = 1.;
            e.pos.tr_type = q3_shared::state::tr_type::LINEAR;
            e.pos.tr_time = self.cg.time;
            e.pos.tr_base = position;
            e.pos.tr_delta = velocity;
            position += step;
            distance = (distance as f32 + spacing) as i32;
        }
        Ok(())
    }

    /// `CG_SmokePuff`: adds a smoke puff or blood trail localEntity;
    /// returns its index.
    #[allow(clippy::too_many_arguments)]
    pub fn smoke_puff(
        &mut self,
        p: Vec3,
        vel: Vec3,
        radius: f32,
        r: f32,
        g: f32,
        b: f32,
        a: f32,
        duration: f32,
        start_time: i32,
        fade_in_time: i32,
        le_flags: i32,
        shader: i32,
    ) -> usize {
        use q3_shared::{
            state::{Trajectory, tr_type},
            tr_types::{RT_SPRITE, RefEntity},
        };
        let i = self.alloc_local_entity();
        let rotation = q3_shared::math::q_random(&mut self.puff_seed) * 360.;
        let e = &mut self.local_ents.ents[i];
        e.le_type = LE_MOVE_SCALE_FADE;
        e.le_flags = le_flags;
        e.start_time = start_time;
        e.end_time = (start_time as f32 + duration) as i32;
        e.life_rate = 1. / (e.end_time - fade_in_time.max(start_time)) as f32;
        e.fade_in_time = fade_in_time;
        e.color = [r, g, b, a];
        e.radius = radius;
        e.pos = Trajectory {
            tr_type: tr_type::LINEAR,
            tr_time: start_time,
            tr_base: p,
            tr_delta: vel,
            ..Default::default()
        };
        e.ref_entity = RefEntity {
            re_type: RT_SPRITE,
            shader_time: start_time as f32 / 1000.,
            origin: p,
            radius,
            rotation,
            custom_shader: if self.cgs.glconfig.hardware_type == 3 {
                self.cgs.media.smoke_puff_rage_pro_shader
            } else {
                shader
            },
            shader_rgba: if self.cgs.glconfig.hardware_type == 3 {
                [255; 4]
            } else {
                [(r * 255.) as u8, (g * 255.) as u8, (b * 255.) as u8, 255]
            },
            ..Default::default()
        };
        i
    }

    /// `CG_SpawnEffect`: player teleporting in or out.
    pub fn spawn_effect(&mut self, org: Vec3) {
        let i = self.alloc_local_entity();
        let e = &mut self.local_ents.ents[i];
        e.le_type = LE_FADE_RGB;
        e.color = [1.; 4];
        e.start_time = self.cg.time;
        e.end_time = e.start_time + 500;
        e.life_rate = 1. / 500.;
        e.ref_entity = q3_shared::tr_types::RefEntity {
            origin: org + Vec3([0., 0., -24.]),
            axis: q3_shared::math::AXIS_DEFAULT,
            h_model: self.cgs.media.teleport_effect_model,
            custom_shader: self.cgs.media.teleport_effect_shader,
            shader_time: self.cg.time as f32 * 0.001,
            shader_rgba: [255; 4],
            ..Default::default()
        };
    }

    /// `CG_ScorePlum`.
    pub fn score_plum(&mut self, client: i32, org: Vec3, score: i32) {
        if client != self.cg.predicted_player_state.client_num || self.cv.cg_score_plum.integer == 0
        {
            return;
        }
        let i = self.alloc_local_entity();
        let e = &mut self.local_ents.ents[i];
        e.le_type = LE_SCOREPLUM;
        e.start_time = self.cg.time;
        e.end_time = e.start_time + 4000;
        e.pos.tr_base = org;
        e.radius = score as f32;
        e.life_rate = 1. / 4000.;
        e.color = [1.; 4];
        if (org[2] - self.last_plum_height).abs() <= 20. {
            e.pos.tr_base[2] -= 20.;
        }
        self.last_plum_height = org[2];
        e.ref_entity.re_type = q3_shared::tr_types::RT_SPRITE;
        e.ref_entity.radius = 16.;
        e.ref_entity.axis = q3_shared::math::AXIS_DEFAULT;
    }

    /// `CG_MakeExplosion`; returns the local entity index.
    pub fn make_explosion(
        &mut self,
        origin: Vec3,
        dir: Vec3,
        model: i32,
        shader: i32,
        msec: i32,
        is_sprite: bool,
    ) -> usize {
        use q3_shared::{
            math::{AXIS_DEFAULT, rotate_around_direction},
            tr_types::*,
        };
        let i = self.alloc_local_entity();
        let start = self.cg.time - (self.rand() & 63);
        let angle = (self.rand() % 360) as f32;
        let mut axis = AXIS_DEFAULT;
        if dir != Vec3::ZERO {
            axis[0] = dir;
            rotate_around_direction(&mut axis, angle);
        }
        let e = &mut self.local_ents.ents[i];
        e.le_type = if is_sprite {
            LE_SPRITE_EXPLOSION
        } else {
            LE_EXPLOSION
        };
        e.start_time = start;
        e.end_time = start + msec.max(1);
        e.radius = 30.;
        e.ref_entity = RefEntity {
            re_type: if is_sprite { RT_SPRITE } else { RT_MODEL },
            h_model: model,
            custom_shader: shader,
            origin: if is_sprite {
                origin + dir * 16.
            } else {
                origin
            },
            rotation: angle,
            axis,
            shader_time: start as f32 * 0.001,
            shader_rgba: [255; 4],
            ..Default::default()
        };
        i
    }

    /// `CG_Bleed`: this is the spurt of blood when a character gets hit.
    pub fn bleed(&mut self, origin: Vec3, entity_num: i32) {
        if self.cv.cg_blood.integer == 0 {
            return;
        }
        let i = self.alloc_local_entity();
        let rotation = (self.rand() % 360) as f32;
        let local = entity_num == self.snap().ps.client_num;
        let e = &mut self.local_ents.ents[i];
        e.le_type = LE_EXPLOSION;
        e.start_time = self.cg.time;
        e.end_time = self.cg.time + 500;
        e.ref_entity = q3_shared::tr_types::RefEntity {
            origin,
            rotation,
            radius: 24.,
            re_type: q3_shared::tr_types::RT_SPRITE,
            renderfx: if local {
                q3_shared::tr_types::RF_THIRD_PERSON
            } else {
                0
            },
            custom_shader: self.cgs.media.blood_explosion_shader,
            ..Default::default()
        };
    }

    /// `CG_GibPlayer`: generated a bunch of gibs launching out from the
    /// bodies location.
    pub fn gib_player(&mut self, _imp: &mut dyn CgameImport, player_origin: Vec3) -> Q3Result<()> {
        if self.cv.cg_blood.integer == 0 {
            return Ok(());
        }
        let velocity = |cg: &mut Self| {
            Vec3([
                cg.crandom() * 250.,
                cg.crandom() * 250.,
                250. + cg.crandom() * 250.,
            ])
        };
        let head_velocity = velocity(self);
        let head = if self.rand() & 1 != 0 {
            self.cgs.media.gib_skull
        } else {
            self.cgs.media.gib_brain
        };
        self.launch_gib(head, player_origin, head_velocity);
        if self.cv.cg_gibs.integer == 0 {
            return Ok(());
        }
        let m = &self.cgs.media;
        let models = [
            m.gib_abdomen,
            m.gib_arm,
            m.gib_chest,
            m.gib_fist,
            m.gib_foot,
            m.gib_forearm,
            m.gib_intestine,
            m.gib_leg,
            m.gib_leg,
        ];
        for model in models {
            let vel = velocity(self);
            self.launch_gib(model, player_origin, vel);
        }
        Ok(())
    }

    /// `CG_BigExplode`.
    pub fn big_explode(&mut self, _imp: &mut dyn CgameImport, player_origin: Vec3) -> Q3Result<()> {
        if self.cv.cg_blood.integer != 0 {
            for mul in [1., 1., 1.5, 2., 2.5] {
                let vel = Vec3([
                    self.crandom() * 100. * mul,
                    self.crandom() * 100. * mul,
                    150. + self.crandom() * 100.,
                ]);
                self.launch_explode(self.cgs.media.smoke2, player_origin, vel);
            }
        }
        Ok(())
    }
}

impl Cg {
    /// `CG_LaunchGib`.
    fn launch_gib(&mut self, model: i32, origin: Vec3, velocity: Vec3) {
        let i = self.alloc_local_entity();
        let end = (self.cg.time.wrapping_add(5000) as f32 + self.random() * 3000.) as i32;
        let e = &mut self.local_ents.ents[i];
        e.le_type = LE_FRAGMENT;
        e.start_time = self.cg.time;
        e.end_time = end;
        e.bounce_factor = 0.6;
        e.le_mark_type = LEMT_BLOOD;
        e.le_bounce_sound_type = LEBS_BLOOD;
        e.ref_entity = q3_shared::tr_types::RefEntity {
            origin,
            h_model: model,
            axis: q3_shared::math::AXIS_DEFAULT,
            ..Default::default()
        };
        e.pos = q3_shared::state::Trajectory {
            tr_type: q3_shared::state::tr_type::GRAVITY,
            tr_time: self.cg.time,
            tr_base: origin,
            tr_delta: velocity,
            ..Default::default()
        };
    }

    /// `CG_LaunchExplode`.
    fn launch_explode(&mut self, model: i32, origin: Vec3, velocity: Vec3) {
        let i = self.alloc_local_entity();
        let end = (self.cg.time.wrapping_add(10000) as f32 + self.random() * 6000.) as i32;
        let e = &mut self.local_ents.ents[i];
        e.le_type = LE_FRAGMENT;
        e.start_time = self.cg.time;
        e.end_time = end;
        e.bounce_factor = 0.1;
        e.le_mark_type = LEMT_NONE;
        e.le_bounce_sound_type = LEBS_BRASS;
        e.ref_entity = q3_shared::tr_types::RefEntity {
            origin,
            h_model: model,
            axis: q3_shared::math::AXIS_DEFAULT,
            ..Default::default()
        };
        e.pos = q3_shared::state::Trajectory {
            tr_type: q3_shared::state::tr_type::GRAVITY,
            tr_time: self.cg.time,
            tr_base: origin,
            tr_delta: velocity,
            ..Default::default()
        };
    }
}
