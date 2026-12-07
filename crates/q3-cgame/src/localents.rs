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

    /// `CG_AddLocalEntities`.
    pub fn add_local_entities(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        let mut blood_trail = Vec::new();
        let mut i = self.local_ents.ents[MAX_LOCAL_ENTITIES].prev;
        while i != MAX_LOCAL_ENTITIES {
            let e = self.local_ents.ents[i];
            let prev = e.prev;
            if self.cg.time >= e.end_time {
                self.free_local_entity(i);
            } else {
                let mut re = e.ref_entity;
                let life =
                    ((e.end_time - self.cg.time) as f32 / (e.end_time - e.start_time).max(1) as f32).clamp(0., 1.);

                match e.le_type {
                    LE_FALL_SCALE_FADE => {
                        self.add_blood_puff(imp, i)?;
                        i = prev;
                        continue;
                    }
                    LE_MOVE_SCALE_FADE | LE_SCALE_FADE => {
                        if e.le_type == LE_MOVE_SCALE_FADE {
                            re.origin = q3_bg::bg_evaluate_trajectory(&e.pos, self.cg.time)?;
                        }
                        if (re.origin - self.cg.refdef.vieworg).length() < e.radius {
                            self.free_local_entity(i);
                            i = prev;
                            continue;
                        }
                        let alpha = if self.cg.time < e.fade_in_time {
                            (self.cg.time - e.start_time) as f32 / (e.fade_in_time - e.start_time).max(1) as f32
                        } else {
                            (e.end_time - self.cg.time) as f32
                                / (e.end_time - e.start_time.max(e.fade_in_time)).max(1) as f32
                        };
                        re.shader_rgba[3] = (255. * e.color[3] * alpha.clamp(0., 1.)) as u8;
                        if e.le_flags & LEF_PUFF_DONT_SCALE == 0 {
                            re.radius = e.radius * (1. - alpha) + 8.;
                        }
                    }
                    LE_FADE_RGB => re.shader_rgba = e.color.map(|c| (255. * c * life) as u8),
                    LE_SPRITE_EXPLOSION => {
                        re.radius = 30. + 42. * (1. - life);
                        re.shader_rgba[3] = (255. * 0.33 * life) as u8;
                    }
                    LE_FRAGMENT => {
                        use q3_shared::state::tr_type;
                        if e.pos.tr_type != tr_type::STATIONARY {
                            let target = q3_bg::bg_evaluate_trajectory(&e.pos, self.cg.time)?;
                            let hit = self.trace(
                                imp,
                                re.origin,
                                q3_shared::math::Vec3::ZERO,
                                q3_shared::math::Vec3::ZERO,
                                target,
                                -1,
                                q3_shared::surfaceflags::CONTENTS_SOLID,
                            )?;
                            re.origin = hit.endpos;
                            if hit.fraction < 1. {
                                if imp.cm_point_contents(re.origin, 0)? & q3_shared::surfaceflags::CONTENTS_NODROP != 0
                                {
                                    self.free_local_entity(i);
                                    i = prev;
                                    continue;
                                }
                                let impact =
                                    self.cg.time - self.cg.frametime + (self.cg.frametime as f32 * hit.fraction) as i32;
                                let v = q3_bg::bg_evaluate_trajectory_delta(&e.pos, impact)?;
                                let normal = hit.plane.normal;
                                let reflected = (v - normal * (2. * v.dot(normal))) * e.bounce_factor;
                                if e.le_mark_type == LEMT_BLOOD {
                                    let radius = (16 + (self.rand() & 31)) as f32;
                                    let angle = self.random() * 360.;
                                    self.impact_mark(
                                        imp,
                                        self.cgs.media.blood_mark_shader,
                                        re.origin,
                                        normal,
                                        angle,
                                        1.,
                                        1.,
                                        1.,
                                        1.,
                                        true,
                                        radius,
                                        false,
                                    )?;
                                }
                                if e.le_bounce_sound_type == LEBS_BLOOD && self.rand() & 1 != 0 {
                                    let sounds = [
                                        self.cgs.media.gib_bounce1_sound,
                                        self.cgs.media.gib_bounce2_sound,
                                        self.cgs.media.gib_bounce3_sound,
                                    ];
                                    let sound = sounds[(self.rand() as usize & 3).min(2)];
                                    imp.s_start_sound(Some(re.origin), q3_shared::ENTITYNUM_WORLD, CHAN_AUTO, sound)?;
                                }
                                let stored = &mut self.local_ents.ents[i];
                                stored.le_mark_type = LEMT_NONE;
                                stored.le_bounce_sound_type = LEBS_NONE;
                                stored.pos.tr_time = self.cg.time;
                                stored.pos.tr_base = re.origin;
                                stored.pos.tr_delta = reflected;
                                if hit.allsolid || normal[2] > 0. && reflected[2] < 40. {
                                    stored.pos.tr_type = tr_type::STATIONARY;
                                }
                            }
                            if hit.fraction == 1. && e.le_bounce_sound_type == LEBS_BLOOD {
                                let start = (self.cg.time - self.cg.frametime).max(self.cg.time - 1999);
                                for t in ((start.div_euclid(150) + 1) * 150..=self.cg.time).step_by(150) {
                                    blood_trail.push((t, q3_bg::bg_evaluate_trajectory(&e.pos, t)?));
                                }
                            }
                            if hit.fraction == 1. && e.le_flags & LEF_TUMBLE != 0 {
                                re.axis = q3_shared::math::angles_to_axis(q3_bg::bg_evaluate_trajectory(
                                    &e.angles,
                                    self.cg.time,
                                )?);
                            }
                            self.local_ents.ents[i].ref_entity = re;
                        } else if e.end_time - self.cg.time < SINK_TIME {
                            re.lighting_origin = re.origin;
                            re.renderfx |= q3_shared::tr_types::RF_LIGHTING_ORIGIN;
                            re.origin[2] -= 16. * (1. - (e.end_time - self.cg.time) as f32 / SINK_TIME as f32);
                        }
                    }
                    LE_SCOREPLUM => {
                        let score = e.radius as i32;
                        let digits = score.to_string();
                        let axis = self.cg.refdef.viewaxis;
                        let org = e.pos.tr_base
                            + q3_shared::math::Vec3([0., 0., 10. + 100. * (1. - life)])
                            + axis[1] * (10. * (life * std::f32::consts::TAU).sin());
                        for (j, b) in digits.bytes().enumerate() {
                            let digit = if b == b'-' { 10 } else { (b - b'0') as usize };
                            let sprite = q3_shared::tr_types::RefEntity {
                                re_type: q3_shared::tr_types::RT_SPRITE,
                                origin: org + axis[1] * ((digits.len() as f32 * 0.5 - j as f32) * 8.),
                                radius: 4.,
                                custom_shader: self.cgs.media.number_shaders[digit],
                                shader_rgba: {
                                    let [r, g, b] = match score {
                                        ..0 => [255, 17, 17],
                                        50.. => [255, 0, 255],
                                        20.. => [0, 0, 255],
                                        10.. => [255, 255, 0],
                                        2.. => [0, 255, 0],
                                        _ => [255; 3],
                                    };
                                    [r, g, b, (life * 1020.) as u8]
                                },
                                ..Default::default()
                            };
                            imp.r_add_ref_entity_to_scene(&sprite)?;
                        }
                        i = prev;
                        continue;
                    }
                    _ => {}
                }
                if e.light > 0. {
                    let rgb = e.light_color;
                    imp.r_add_light_to_scene(re.origin, e.light * (life * 2.).min(1.), rgb[0], rgb[1], rgb[2]);
                }
                imp.r_add_ref_entity_to_scene(&re)?;
            }
            i = prev;
        }
        // Allocating a puff may recycle a fragment that the traversal still needs.
        for (t, origin) in blood_trail {
            let i = self.smoke_puff(
                origin,
                q3_shared::math::Vec3::ZERO,
                20.,
                1.,
                1.,
                1.,
                1.,
                2000.,
                t,
                0,
                0,
                self.cgs.media.blood_trail_shader,
            );
            let e = &mut self.local_ents.ents[i];
            e.le_type = LE_FALL_SCALE_FADE;
            e.pos.tr_delta[2] = 40.;
            self.add_blood_puff(imp, i)?;
        }
        Ok(())
    }

    fn add_blood_puff(&mut self, imp: &mut dyn CgameImport, i: usize) -> Q3Result<()> {
        let e = &self.local_ents.ents[i];
        let age = (self.cg.time - e.start_time) as f32 / (e.end_time - e.start_time) as f32;
        let mut re = e.ref_entity;
        re.origin[2] = e.pos.tr_base[2] - age * e.pos.tr_delta[2];
        if (re.origin - self.cg.refdef.vieworg).length() < e.radius {
            self.free_local_entity(i);
            return Ok(());
        }
        re.radius = 16. + age * e.radius;
        re.shader_rgba[3] = (255. * (1. - age) * e.color[3]) as u8;
        imp.r_add_ref_entity_to_scene(&re)
    }
}
