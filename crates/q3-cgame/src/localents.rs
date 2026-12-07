//! Every frame, generate renderer commands for locally processed entities,
//! like smoke puffs, gibs, shells, etc. (port of
//! `code/cgame/cg_localents.c`).

use q3_common::error::Q3Result;

use crate::CgameImport;
use crate::local::*;

pub const MAX_LOCAL_ENTITIES: usize = 512;

/// `cg_localEntities`, `cg_activeLocalEntities` and
/// `cg_freeLocalEntities`: the pool. Links are indices; index
/// [`MAX_LOCAL_ENTITIES`] is the `cg_activeLocalEntities` sentinel.
#[derive(Debug, Clone)]
pub struct LocalEntities {
    /// `cg_localEntities` plus the sentinel at the end.
    pub ents: Vec<LocalEntity>,
    /// Head of the free list (single linked through `next`), `None` =
    /// NULL.
    pub free: Option<usize>,
}

impl Default for LocalEntities {
    fn default() -> Self {
        LocalEntities {
            ents: vec![LocalEntity::default(); MAX_LOCAL_ENTITIES + 1],
            free: None,
        }
    }
}

impl Cg {
    /// `CG_InitLocalEntities`: this is called at startup and for tournament
    /// restarts.
    pub fn init_local_entities(&mut self) {
        let pool = &mut self.local_ents;
        let sentinel = MAX_LOCAL_ENTITIES;
        for (i, e) in pool.ents.iter_mut().enumerate() {
            *e = LocalEntity::default();
            e.next = i + 1;
        }
        pool.ents[sentinel].next = sentinel;
        pool.ents[sentinel].prev = sentinel;
        pool.free = Some(0);
    }

    /// `CG_FreeLocalEntity`.
    pub fn free_local_entity(&mut self, le: usize) {
        let pool = &mut self.local_ents;
        let entry = pool.ents[le];
        pool.ents[entry.prev].next = entry.next;
        pool.ents[entry.next].prev = entry.prev;
        pool.ents[le].next = pool.free.unwrap_or(MAX_LOCAL_ENTITIES);
        pool.free = Some(le);
    }

    /// `CG_AllocLocalEntity`: will always succeed, even if it requires
    /// freeing an old active entity. Returns the pool index.
    pub fn alloc_local_entity(&mut self) -> usize {
        if self.local_ents.free.is_none() {
            self.free_local_entity(self.local_ents.ents[MAX_LOCAL_ENTITIES].prev);
        }
        let pool = &mut self.local_ents;
        let i = pool.free.unwrap();
        let free = pool.ents[i].next;
        pool.free = (free != MAX_LOCAL_ENTITIES).then_some(free);
        let next = pool.ents[MAX_LOCAL_ENTITIES].next;
        pool.ents[i] = LocalEntity {
            prev: MAX_LOCAL_ENTITIES,
            next,
            ..Default::default()
        };
        pool.ents[next].prev = i;
        pool.ents[MAX_LOCAL_ENTITIES].next = i;
        i
    }

    /// `CG_BloodTrail`.
    fn blood_trail(&mut self, i: usize) -> Q3Result<()> {
        let start = 150 * ((self.cg.time - self.cg.frametime + 150) / 150);
        let end = 150 * (self.cg.time / 150);
        for time in (start..=end).step_by(150) {
            let origin = q3_bg::bg_evaluate_trajectory(&self.local_ents.ents[i].pos, time)?;
            let n = self.smoke_puff(
                origin,
                q3_shared::math::Vec3::ZERO,
                20.,
                1.,
                1.,
                1.,
                1.,
                2000.,
                time,
                0,
                0,
                self.cgs.media.blood_trail_shader,
            );
            self.local_ents.ents[n].le_type = LE_FALL_SCALE_FADE;
            self.local_ents.ents[n].pos.tr_delta[2] = 40.;
        }
        Ok(())
    }

    /// `CG_FragmentBounceMark`.
    fn fragment_bounce_mark(
        &mut self,
        imp: &mut dyn CgameImport,
        i: usize,
        hit: &q3_shared::state::Trace,
    ) -> Q3Result<()> {
        let mark = match self.local_ents.ents[i].le_mark_type {
            LEMT_BLOOD => Some((self.cgs.media.blood_mark_shader, 16 + (self.rand() & 31))),
            LEMT_BURN => Some((self.cgs.media.burn_mark_shader, 8 + (self.rand() & 15))),
            _ => None,
        };
        if let Some((shader, radius)) = mark {
            let angle = self.random() * 360.;
            self.impact_mark(
                imp,
                shader,
                hit.endpos,
                hit.plane.normal,
                angle,
                1.,
                1.,
                1.,
                1.,
                true,
                radius as f32,
                false,
            )?;
        }
        self.local_ents.ents[i].le_mark_type = LEMT_NONE;
        Ok(())
    }

    /// `CG_FragmentBounceSound`.
    fn fragment_bounce_sound(
        &mut self,
        imp: &mut dyn CgameImport,
        i: usize,
        hit: &q3_shared::state::Trace,
    ) -> Q3Result<()> {
        if self.local_ents.ents[i].le_bounce_sound_type == LEBS_BLOOD && self.rand() & 1 != 0 {
            let sound = match self.rand() & 3 {
                0 => self.cgs.media.gib_bounce1_sound,
                1 => self.cgs.media.gib_bounce2_sound,
                _ => self.cgs.media.gib_bounce3_sound,
            };
            imp.s_start_sound(
                Some(hit.endpos),
                q3_shared::ENTITYNUM_WORLD,
                CHAN_AUTO,
                sound,
            )?;
        }
        self.local_ents.ents[i].le_bounce_sound_type = LEBS_NONE;
        Ok(())
    }

    /// `CG_ReflectVelocity`.
    fn reflect_velocity(&mut self, i: usize, hit: &q3_shared::state::Trace) -> Q3Result<()> {
        let e = &mut self.local_ents.ents[i];
        let time = ((self.cg.time - self.cg.frametime) as f32
            + self.cg.frametime as f32 * hit.fraction) as i32;
        let v = q3_bg::bg_evaluate_trajectory_delta(&e.pos, time)?;
        let n = hit.plane.normal;
        e.pos.tr_delta = (v - n * (2. * v.dot(n))) * e.bounce_factor;
        e.pos.tr_base = hit.endpos;
        e.pos.tr_time = self.cg.time;
        let z = e.pos.tr_delta[2];
        if hit.allsolid || n[2] > 0. && (z < 40. || z < -(self.cg.frametime as f32) * z) {
            e.pos.tr_type = q3_shared::state::tr_type::STATIONARY;
        }
        Ok(())
    }

    /// `CG_AddFragment`.
    /// ioq3 fix: check moving brush contents when removing fragments in nodrop volumes.
    fn add_fragment(&mut self, imp: &mut dyn CgameImport, i: usize) -> Q3Result<()> {
        use q3_shared::{
            math::Vec3,
            surfaceflags::{CONTENTS_NODROP, CONTENTS_SOLID},
        };
        let e = &mut self.local_ents.ents[i];
        if e.pos.tr_type == q3_shared::state::tr_type::STATIONARY {
            let t = e.end_time - self.cg.time;
            if t < SINK_TIME {
                e.ref_entity.lighting_origin = e.ref_entity.origin;
                e.ref_entity.renderfx |= q3_shared::tr_types::RF_LIGHTING_ORIGIN;
                let mut re = e.ref_entity;
                re.origin[2] -= 16. * (1. - t as f32 / SINK_TIME as f32);
                return imp.r_add_ref_entity_to_scene(&re);
            }
            return imp.r_add_ref_entity_to_scene(&e.ref_entity);
        }
        let dest = q3_bg::bg_evaluate_trajectory(&e.pos, self.cg.time)?;
        let start = e.ref_entity.origin;
        let hit = self.trace(imp, start, Vec3::ZERO, Vec3::ZERO, dest, -1, CONTENTS_SOLID)?;
        if hit.fraction == 1. {
            let e = &mut self.local_ents.ents[i];
            e.ref_entity.origin = dest;
            if e.le_flags & LEF_TUMBLE != 0 {
                e.ref_entity.axis = q3_shared::math::angles_to_axis(q3_bg::bg_evaluate_trajectory(
                    &e.angles,
                    self.cg.time,
                )?);
            }
            imp.r_add_ref_entity_to_scene(&e.ref_entity)?;
            if e.le_bounce_sound_type == LEBS_BLOOD {
                self.blood_trail(i)?
            }
        } else if self.point_contents(imp, hit.endpos, 0)? & CONTENTS_NODROP != 0 {
            self.free_local_entity(i);
        } else {
            self.fragment_bounce_mark(imp, i, &hit)?;
            self.fragment_bounce_sound(imp, i, &hit)?;
            self.reflect_velocity(i, &hit)?;
            imp.r_add_ref_entity_to_scene(&self.local_ents.ents[i].ref_entity)?;
        }
        Ok(())
    }

    /// `CG_AddFadeRGB`.
    fn add_fade_rgb(&mut self, imp: &mut dyn CgameImport, i: usize) -> Q3Result<()> {
        let e = &mut self.local_ents.ents[i];
        let c = (e.end_time - self.cg.time) as f32 * e.life_rate * 255.;
        e.ref_entity.shader_rgba = e.color.map(|x| (x * c) as i32 as u8);
        imp.r_add_ref_entity_to_scene(&e.ref_entity)
    }

    /// `CG_AddMoveScaleFade`.
    fn add_move_scale_fade(&mut self, imp: &mut dyn CgameImport, i: usize) -> Q3Result<()> {
        let e = &mut self.local_ents.ents[i];
        let c = if e.fade_in_time > e.start_time && self.cg.time < e.fade_in_time {
            1. - (e.fade_in_time - self.cg.time) as f32 / (e.fade_in_time - e.start_time) as f32
        } else {
            (e.end_time - self.cg.time) as f32 * e.life_rate
        };
        e.ref_entity.shader_rgba[3] = (255. * c * e.color[3]) as i32 as u8;
        if e.le_flags & LEF_PUFF_DONT_SCALE == 0 {
            e.ref_entity.radius = e.radius * (1. - c) + 8.;
        }
        e.ref_entity.origin = q3_bg::bg_evaluate_trajectory(&e.pos, self.cg.time)?;
        if (e.ref_entity.origin - self.cg.refdef.vieworg).length() < e.radius {
            self.free_local_entity(i);
            return Ok(());
        }
        imp.r_add_ref_entity_to_scene(&e.ref_entity)
    }

    /// `CG_AddScaleFade`.
    fn add_scale_fade(&mut self, imp: &mut dyn CgameImport, i: usize) -> Q3Result<()> {
        let e = &mut self.local_ents.ents[i];
        let c = (e.end_time - self.cg.time) as f32 * e.life_rate;
        e.ref_entity.shader_rgba[3] = (255. * c * e.color[3]) as i32 as u8;
        e.ref_entity.radius = e.radius * (1. - c) + 8.;
        if (e.ref_entity.origin - self.cg.refdef.vieworg).length() < e.radius {
            self.free_local_entity(i);
            return Ok(());
        }
        imp.r_add_ref_entity_to_scene(&e.ref_entity)
    }

    /// `CG_AddFallScaleFade`.
    fn add_fall_scale_fade(&mut self, imp: &mut dyn CgameImport, i: usize) -> Q3Result<()> {
        let e = &mut self.local_ents.ents[i];
        let c = (e.end_time - self.cg.time) as f32 * e.life_rate;
        e.ref_entity.shader_rgba[3] = (255. * c * e.color[3]) as i32 as u8;
        e.ref_entity.origin[2] = e.pos.tr_base[2] - (1. - c) * e.pos.tr_delta[2];
        e.ref_entity.radius = e.radius * (1. - c) + 16.;
        if (e.ref_entity.origin - self.cg.refdef.vieworg).length() < e.radius {
            self.free_local_entity(i);
            return Ok(());
        }
        imp.r_add_ref_entity_to_scene(&e.ref_entity)
    }

    /// `CG_AddExplosion`.
    fn add_explosion(&self, imp: &mut dyn CgameImport, i: usize) -> Q3Result<()> {
        let e = &self.local_ents.ents[i];
        imp.r_add_ref_entity_to_scene(&e.ref_entity)?;
        if e.light != 0. {
            let t = (self.cg.time - e.start_time) as f32 / (e.end_time - e.start_time) as f32;
            let scale = if t < 0.5 { 1. } else { 1. - (t - 0.5) * 2. };
            let rgb = e.light_color;
            imp.r_add_light_to_scene(e.ref_entity.origin, e.light * scale, rgb[0], rgb[1], rgb[2]);
        }
        Ok(())
    }

    /// `CG_AddSpriteExplosion`.
    fn add_sprite_explosion(&self, imp: &mut dyn CgameImport, i: usize) -> Q3Result<()> {
        let e = &self.local_ents.ents[i];
        let c = ((e.end_time - self.cg.time) as f32 / (e.end_time - e.start_time) as f32).min(1.);
        let mut re = e.ref_entity;
        re.shader_rgba = [255, 255, 255, (255. * c * 0.33) as u8];
        re.radius = 42. * (1. - c) + 30.;
        re.re_type = q3_shared::tr_types::RT_SPRITE;
        imp.r_add_ref_entity_to_scene(&re)?;
        if e.light != 0. {
            let t = (self.cg.time - e.start_time) as f32 / (e.end_time - e.start_time) as f32;
            let scale = if t < 0.5 { 1. } else { 1. - (t - 0.5) * 2. };
            let rgb = e.light_color;
            imp.r_add_light_to_scene(re.origin, e.light * scale, rgb[0], rgb[1], rgb[2]);
        }
        Ok(())
    }

    /// `CG_AddScorePlum`.
    fn add_score_plum(&mut self, imp: &mut dyn CgameImport, i: usize) -> Q3Result<()> {
        use q3_shared::math::Vec3;
        let e = &mut self.local_ents.ents[i];
        let c = (e.end_time - self.cg.time) as f32 * e.life_rate;
        let score = e.radius as i32;
        let rgb = match score {
            ..0 => [255, 17, 17],
            50.. => [255, 0, 255],
            20.. => [0, 0, 255],
            10.. => [255, 255, 0],
            2.. => [0, 255, 0],
            _ => [255; 3],
        };
        let re = &mut e.ref_entity;
        re.shader_rgba = [
            rgb[0],
            rgb[1],
            rgb[2],
            if c < 0.25 { (1020. * c) as u8 } else { 255 },
        ];
        re.radius = 4.;
        let mut origin = e.pos.tr_base;
        origin[2] += 110. - c * 100.;
        let side = (self.cg.refdef.vieworg - origin)
            .cross(Vec3([0., 0., 1.]))
            .normalized()
            .0;
        origin += side * (-10. + 20. * (c as f64 * std::f64::consts::TAU).sin() as f32);
        if (origin - self.cg.refdef.vieworg).length() < 20. {
            self.free_local_entity(i);
            return Ok(());
        }
        let digits = score.to_string();
        for (j, b) in digits.bytes().enumerate() {
            re.origin = origin + side * ((digits.len() as f32 / 2. - j as f32) * 8.);
            re.custom_shader =
                self.cgs.media.number_shaders[if b == b'-' { 10 } else { (b - b'0') as usize }];
            imp.r_add_ref_entity_to_scene(re)?;
        }
        Ok(())
    }

    /// `CG_AddLocalEntities`.
    pub fn add_local_entities(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        let mut i = self.local_ents.ents[MAX_LOCAL_ENTITIES].prev;
        while i != MAX_LOCAL_ENTITIES {
            let e = &self.local_ents.ents[i];
            let next = e.prev;
            if self.cg.time >= e.end_time {
                self.free_local_entity(i)
            } else {
                match e.le_type {
                    LE_MARK => {}
                    LE_FRAGMENT => self.add_fragment(imp, i)?,
                    LE_EXPLOSION => self.add_explosion(imp, i)?,
                    LE_SPRITE_EXPLOSION => self.add_sprite_explosion(imp, i)?,
                    LE_MOVE_SCALE_FADE => self.add_move_scale_fade(imp, i)?,
                    LE_SCALE_FADE => self.add_scale_fade(imp, i)?,
                    LE_FALL_SCALE_FADE => self.add_fall_scale_fade(imp, i)?,
                    LE_FADE_RGB => self.add_fade_rgb(imp, i)?,
                    LE_SCOREPLUM => self.add_score_plum(imp, i)?,
                    _ => return Err(imp.error(&format!("Bad leType: {}", e.le_type))),
                }
            }
            i = next;
        }
        Ok(())
    }
}
