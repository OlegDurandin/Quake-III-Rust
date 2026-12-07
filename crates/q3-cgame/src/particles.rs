//! Particles linked into baseq3 via the second half of cg_marks.c.
use crate::{CgameImport, local::*};
use q3_common::error::Q3Result;
use q3_shared::{
    math::{Vec3, angle_vectors, vec_to_angles},
    state::EntityState,
    tr_types::PolyVert,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Kind {
    #[default]
    None,
    Snow,
    SnowTurbulent,
    Flurry,
    Bubble,
    BubbleTurbulent,
    Smoke,
    ImpactSmoke,
    Animated,
    Sprite,
    FlatScaleUp,
    FlatFade,
}
#[derive(Debug, Clone, Copy, Default)]
struct Particle {
    kind: Kind,
    time: f32,
    end_time: f32,
    start_fade: f32,
    origin: Vec3,
    velocity: Vec3,
    acceleration: Vec3,
    width: f32,
    height: f32,
    end_width: f32,
    end_height: f32,
    start: f32,
    end: f32,
    shader: i32,
    color: i32,
    alpha: f32,
    alpha_velocity: f32,
    rotate: bool,
    roll: i32,
    accumulated_roll: i32,
    area: i32,
    linked: bool,
}
const BLOOD_RED: i32 = 2;
const EMISSIVE_FADE: i32 = 3;
const GREY75: i32 = 4;
const MAX_PARTICLES: usize = 1024;
#[derive(Debug, Clone, Default)]
pub struct Particles {
    pub initparticles: bool,
    frames: [i32; 23],
    pool: Vec<Particle>,
    free: Vec<usize>,
    active: Vec<usize>,
    roll: f32,
    old_time: f32,
}
impl Particles {
    // Reusing a slot preserves fields the corresponding C emitter does not initialize.
    fn allocate(&mut self) -> Option<usize> {
        let i = self.free.pop()?;
        self.active.push(i);
        Some(i)
    }
}

impl Cg {
    /// `CG_ClearParticles`.
    pub fn clear_particles(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        self.particles.pool = vec![Particle::default(); MAX_PARTICLES];
        self.particles.active.clear();
        self.particles.free = (0..MAX_PARTICLES).rev().collect();
        self.particles.old_time = self.cg.time as f32;
        for (i, h) in self.particles.frames.iter_mut().enumerate() {
            *h = imp.r_register_shader(&format!("explode1{}", i + 1))?;
        }
        self.particles.initparticles = true;
        Ok(())
    }

    /// `CG_AddParticles`.
    pub fn add_particles(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        if !self.particles.initparticles {
            self.clear_particles(imp)?;
        }
        let now = self.cg.time as f32;
        self.particles.roll += (now - self.particles.old_time) * 0.1;
        self.particles.old_time = now;
        let mut angles = vec_to_angles(self.cg.refdef.viewaxis[0]);
        angles[2] += self.particles.roll * 0.9;
        let rotated = angle_vectors(angles);
        let mut result = Ok(());
        for k in (0..self.particles.active.len()).rev() {
            let i = self.particles.active[k];
            let mut p = self.particles.pool[i];
            let t = (now - p.time) * 0.001;
            let alpha = p.alpha + t * p.alpha_velocity;
            let expired = matches!(
                p.kind,
                Kind::Smoke | Kind::Animated | Kind::ImpactSmoke | Kind::Flurry | Kind::FlatFade
            ) && now > p.end_time;
            let temporary = p.kind == Kind::Sprite && p.end_time < 0.;
            if alpha > 0. && !expired {
                let org = if temporary {
                    p.origin
                } else {
                    p.origin + p.velocity * t + p.acceleration * (t * t)
                };
                result = self.add_particle_to_scene(imp, &mut p, org, rotated);
                if result.is_err() {
                    break;
                }
            }
            if alpha <= 0. || expired || temporary {
                p.kind = Kind::None;
                p.color = 0;
                p.alpha = 0.;
                self.particles.free.push(i);
            }
            self.particles.pool[i] = p;
        }
        self.particles
            .active
            .retain(|&i| self.particles.pool[i].kind != Kind::None);
        result
    }

    /// `CG_AddParticleToScene`.
    fn add_particle_to_scene(
        &mut self,
        imp: &mut dyn CgameImport,
        p: &mut Particle,
        org: Vec3,
        rotated: (Vec3, Vec3, Vec3),
    ) -> Q3Result<()> {
        let now = self.cg.time as f32;
        let axis = self.cg.refdef.viewaxis;
        let distance = (self.snap().ps.origin - org).length();
        let mut right = axis[1];
        let mut up = axis[2];
        let mut ratio = (now - p.time) / (p.end_time - p.time);
        let mut w = p.width;
        let mut h = p.height;
        let mut rgba = [255; 4];
        let mut count = 4;
        let mut st = [[0., 0.], [0., 1.], [1., 1.], [1., 0.]];
        let coords = match p.kind {
            Kind::Animated | Kind::Sprite => {
                if p.kind == Kind::Animated && ratio >= 1. {
                    ratio = 0.9999;
                }
                w += ratio * (p.end_width - w);
                h += ratio * (p.end_height - h);
                if p.kind == Kind::Animated {
                    if distance < w / 1.5 {
                        return Ok(());
                    }
                    let Some(&shader) = self.particles.frames.get((ratio * 23.).floor() as usize) else {
                        return Ok(());
                    };
                    p.shader = shader;
                }
                if p.roll != 0 {
                    let mut angles = vec_to_angles(axis[0]);
                    angles[2] += p.roll as f32;
                    (_, right, up) = angle_vectors(angles);
                }
                let a = org - up * h - right * w;
                let b = a + up * (2. * h);
                let c = b + right * (2. * w);
                [a, b, c, c - up * (2. * h)]
            }
            Kind::Snow | Kind::SnowTurbulent | Kind::Flurry | Kind::Bubble | Kind::BubbleTurbulent => {
                let bubble = matches!(p.kind, Kind::Bubble | Kind::BubbleTurbulent);
                if p.kind != Kind::Flurry {
                    if bubble && org[2] > p.end {
                        p.time = now;
                        p.origin = org;
                        p.origin[2] = p.start + self.crandom() * 4.;
                        if p.kind == Kind::BubbleTurbulent {
                            p.velocity[0] = self.crandom() * 4.;
                            p.velocity[1] = self.crandom() * 4.;
                        }
                    } else if !bubble && org[2] < p.end {
                        p.time = now;
                        p.origin = org;
                        let span = p.start - p.end;
                        if span <= 0. {
                            return Ok(());
                        }
                        while p.origin[2] < p.end {
                            let next = p.origin[2] + span;
                            if next <= p.origin[2] {
                                return Ok(());
                            }
                            p.origin[2] = next;
                        }
                        if p.kind == Kind::SnowTurbulent {
                            p.velocity[0] = self.crandom() * 16.;
                            p.velocity[1] = self.crandom() * 16.;
                        }
                    }
                    if !p.linked {
                        return Ok(());
                    }
                    p.alpha = 1.;
                }
                if distance > 1024. {
                    return Ok(());
                }
                rgba[3] = (255. * p.alpha) as u8;
                if bubble {
                    [
                        org - up * h - right * w,
                        org - up * h + right * w,
                        org + up * h + right * w,
                        org + up * h - right * w,
                    ]
                } else {
                    count = 3;
                    st = [[1., 0.], [0., 0.], [0., 1.], [0., 0.]];
                    [
                        org - up * h - right * w,
                        org + up * h - right * w,
                        org + up * h + right * w,
                        Vec3::ZERO,
                    ]
                }
            }
            Kind::Smoke | Kind::ImpactSmoke => {
                if p.kind == Kind::ImpactSmoke && distance > 1024. {
                    return Ok(());
                }
                let mut color = match p.color {
                    BLOOD_RED => [0.22, 0., 0.],
                    GREY75 => [(0.25 * (4096. / if distance == 0. { 1. } else { distance })).min(0.5); 3],
                    _ => [1.; 3],
                };
                let mut fade = p.alpha;
                if now > p.start_fade {
                    let inv = 1. - (now - p.start_fade) / (p.end_time - p.start_fade);
                    if p.color == EMISSIVE_FADE {
                        color = [(inv * inv).max(0.); 3];
                    }
                    fade = inv * p.alpha;
                }
                rgba = [
                    (255. * color[0]) as u8,
                    (255. * color[1]) as u8,
                    (255. * color[2]) as u8,
                    if self.cgs.glconfig.hardware_type == 3 {
                        255
                    } else {
                        (255. * fade.min(1.)) as i32 as u8
                    },
                ];
                let axes = if p.kind == Kind::ImpactSmoke {
                    rotated
                } else {
                    let mut angles = vec_to_angles(rotated.0);
                    p.accumulated_roll += p.roll;
                    angles[2] += p.accumulated_roll as f32 * 0.1;
                    angle_vectors(angles)
                };
                if p.rotate {
                    right = axes.1;
                    up = axes.2;
                    w += ratio * (p.end_width - w);
                    h += ratio * (p.end_height - h);
                }
                [
                    org - up * h - right * w,
                    org - up * h + right * w,
                    org + up * h + right * w,
                    org + up * h - right * w,
                ]
            }
            Kind::FlatScaleUp => {
                w = (w + ratio * (p.end_width - w)).min(p.end_width);
                h = (h + ratio * (p.end_height - h)).min(p.end_height);
                let angle = (p.roll as f64).to_radians();
                let sin = (h as f64 * angle.sin() * 2f64.sqrt()) as f32;
                let cos = (w as f64 * angle.cos() * 2f64.sqrt()) as f32;
                if p.color != BLOOD_RED {
                    rgba = [127, 127, 127, 255];
                }
                [
                    org + Vec3([-sin, -cos, 0.]),
                    org + Vec3([-cos, sin, 0.]),
                    org + Vec3([sin, cos, 0.]),
                    org + Vec3([cos, -sin, 0.]),
                ]
            }
            // The C renderer has no vertex construction for P_FLAT_SCALEUP_FADE.
            Kind::None | Kind::FlatFade => return Ok(()),
        };
        if p.shader != 0 {
            let verts: [PolyVert; 4] = std::array::from_fn(|i| PolyVert {
                xyz: coords[i],
                st: st[i],
                modulate: rgba,
            });
            imp.r_add_poly_to_scene(p.shader, &verts[..count])?;
        }
        Ok(())
    }

    /// `CG_ParticleExplosion`.
    #[allow(clippy::too_many_arguments)]
    pub fn particle_explosion(
        &mut self,
        imp: &mut dyn CgameImport,
        anim_str: &str,
        origin: Vec3,
        vel: Vec3,
        duration: i32,
        size_start: i32,
        size_end: i32,
    ) -> Q3Result<()> {
        if !anim_str.eq_ignore_ascii_case("explode1") {
            return Err(imp.error(&format!("CG_ParticleExplosion: unknown animation string: {anim_str}\n")));
        }
        let Some(i) = self.particles.allocate() else {
            return Ok(());
        };
        let roll = if duration < 0 {
            0
        } else {
            (self.crandom() * 179.) as i32
        };
        let p = &mut self.particles.pool[i];
        p.time = self.cg.time as f32;
        p.alpha = 0.5;
        p.alpha_velocity = 0.;
        p.roll = roll;
        p.width = size_start as f32;
        p.height = p.width;
        p.end_width = size_end as f32;
        p.end_height = p.end_width;
        p.end_time = (self.cg.time + duration.saturating_abs()) as f32;
        p.kind = Kind::Animated;
        p.origin = origin;
        p.velocity = vel;
        p.acceleration = Vec3::ZERO;
        Ok(())
    }

    /// `CG_AddParticleShrapnel`. The baseq3 function immediately returns.
    pub fn add_particle_shrapnel(&self, _le: &LocalEntity) {}

    /// `CG_ParticleSnowFlurry`.
    pub fn particle_snow_flurry(&mut self, imp: &mut dyn CgameImport, shader: i32, state: &EntityState) {
        if shader == 0 {
            imp.print("CG_ParticleSnowFlurry pshader == ZERO!\n");
        }
        let Some(i) = self.particles.allocate() else {
            return;
        };
        let large = self.rand() % 100 > 90;
        let velocity = Vec3([
            state.angles[0] * 32. + self.crandom() * 16.,
            state.angles[1] * 32. + self.crandom() * 16.,
            -10. + state.angles[2],
        ]);
        let acceleration = Vec3([self.crandom() * 16., self.crandom() * 16., 0.]);
        let p = &mut self.particles.pool[i];
        p.time = self.cg.time as f32;
        p.alpha_velocity = 0.;
        p.color = 0;
        p.alpha = if large { 0.1 } else { 0.9 };
        p.start = state.origin2[0];
        p.end = state.origin2[1];
        p.end_time = (self.cg.time + state.time) as f32;
        p.start_fade = (self.cg.time + state.time2) as f32;
        p.shader = shader;
        p.height = if large { 32. } else { 1. };
        p.width = p.height;
        p.kind = Kind::Flurry;
        p.origin = state.origin;
        p.velocity = velocity;
        p.acceleration = acceleration;
    }

    /// `CG_ParticleSnow`.
    #[allow(clippy::too_many_arguments)]
    pub fn particle_snow(
        &mut self,
        imp: &mut dyn CgameImport,
        shader: i32,
        origin: Vec3,
        origin2: Vec3,
        turbulent: bool,
        range: f32,
        area: i32,
    ) {
        if shader == 0 {
            imp.print("CG_ParticleSnow pshader == ZERO!\n");
        }
        let Some(i) = self.particles.allocate() else {
            return;
        };
        let size = 1.;
        let vz = -50.;
        let offset = Vec3([
            self.crandom() * range,
            self.crandom() * range,
            self.crandom() * (origin[2] - origin2[2]),
        ]);
        let velocity = if turbulent {
            Vec3([self.crandom() * 16., self.crandom() * 16., -65.])
        } else {
            Vec3([0., 0., vz])
        };
        let p = &mut self.particles.pool[i];
        p.time = self.cg.time as f32;
        p.alpha_velocity = 0.;
        p.color = 0;
        p.alpha = 0.4;
        p.start = origin[2];
        p.end = origin2[2];
        p.shader = shader;
        p.height = size;
        p.width = size;
        p.kind = if turbulent { Kind::SnowTurbulent } else { Kind::Snow };
        p.origin = origin + offset;
        p.velocity = velocity;
        p.acceleration = Vec3::ZERO;
        p.area = area;
        p.linked = true;
    }

    /// `CG_ParticleBubble`.
    #[allow(clippy::too_many_arguments)]
    pub fn particle_bubble(
        &mut self,
        imp: &mut dyn CgameImport,
        shader: i32,
        origin: Vec3,
        origin2: Vec3,
        turbulent: bool,
        range: f32,
        area: i32,
    ) {
        if shader == 0 {
            imp.print("CG_ParticleSnow pshader == ZERO!\n");
        }
        let Some(i) = self.particles.allocate() else {
            return;
        };
        let size = 1. + self.crandom() * 0.5;
        let vz = 50. + self.crandom() * 10.;
        let offset = Vec3([
            self.crandom() * range,
            self.crandom() * range,
            self.crandom() * (origin[2] - origin2[2]),
        ]);
        let velocity = if turbulent {
            Vec3([self.crandom() * 4., self.crandom() * 4., 65.])
        } else {
            Vec3([0., 0., vz])
        };
        let p = &mut self.particles.pool[i];
        p.time = self.cg.time as f32;
        p.alpha_velocity = 0.;
        p.color = 0;
        p.alpha = 0.4;
        p.start = origin[2];
        p.end = origin2[2];
        p.shader = shader;
        p.height = size;
        p.width = size;
        p.kind = if turbulent { Kind::BubbleTurbulent } else { Kind::Bubble };
        p.origin = origin + offset;
        p.velocity = velocity;
        p.acceleration = Vec3::ZERO;
        p.area = area;
        p.linked = true;
    }

    /// `CG_ParticleSmoke`.
    pub fn particle_smoke(&mut self, imp: &mut dyn CgameImport, shader: i32, state: &EntityState) {
        if shader == 0 {
            imp.print("CG_ParticleSmoke == ZERO!\n");
        }
        let Some(i) = self.particles.allocate() else {
            return;
        };
        let roll = (8. + self.crandom() * 4.) as i32;
        let p = &mut self.particles.pool[i];
        p.time = self.cg.time as f32;
        p.alpha_velocity = 0.;
        p.end_time = (self.cg.time + state.time) as f32;
        p.start_fade = (self.cg.time + state.time2) as f32;
        p.color = 0;
        p.alpha = 1.;
        p.start = state.origin[2];
        p.end = state.origin2[2];
        p.shader = shader;
        p.rotate = false;
        p.height = 8.;
        p.width = 8.;
        p.end_width = 32.;
        p.end_height = 32.;
        p.kind = Kind::Smoke;
        p.origin = state.origin;
        p.velocity = Vec3([0., 0., if state.frame == 1 { -5. } else { 5. }]);
        p.acceleration = Vec3::ZERO;
        p.roll = roll;
    }

    /// `CG_ParticleBulletDebris`.
    pub fn particle_bullet_debris(&mut self, origin: Vec3, vel: Vec3, duration: i32) {
        let Some(i) = self.particles.allocate() else {
            return;
        };

        let p = &mut self.particles.pool[i];
        p.time = self.cg.time as f32;
        p.alpha_velocity = 0.;
        p.end_time = (self.cg.time + duration) as f32;
        p.start_fade = (self.cg.time + duration / 2) as f32;
        p.color = EMISSIVE_FADE;
        p.alpha = 1.;
        p.width = 0.5;
        p.height = 0.5;
        p.end_width = 0.5;
        p.end_height = 0.5;
        p.shader = self.cgs.media.tracer_shader;
        p.kind = Kind::Smoke;
        p.origin = origin;
        p.velocity = vel;
        p.velocity[2] -= 20.;
        p.acceleration = Vec3([0., 0., -60.]);
    }

    /// `CG_ParticleImpactSmokePuff`.
    pub fn particle_impact_smoke_puff(&mut self, imp: &mut dyn CgameImport, shader: i32, origin: Vec3) {
        if shader == 0 {
            imp.print("CG_ParticleImpactSmokePuff pshader == ZERO!\n");
        }
        let Some(i) = self.particles.allocate() else {
            return;
        };
        let roll = (self.crandom() * 179.) as i32;
        let width = (self.rand() % 4 + 8) as f32;
        let height = (self.rand() % 4 + 8) as f32;
        let p = &mut self.particles.pool[i];
        p.time = self.cg.time as f32;
        p.alpha_velocity = 0.;
        p.alpha = 0.25;
        p.roll = roll;
        p.shader = shader;
        p.start_fade = (self.cg.time + 100) as f32;
        p.end_time = (self.cg.time + 500) as f32;
        p.width = width;
        p.height = height;
        p.end_width = width * 2.;
        p.end_height = height * 2.;
        p.kind = Kind::ImpactSmoke;
        p.origin = origin;
        p.velocity = Vec3([0., 0., 20.]);
        p.acceleration = p.velocity;
        p.rotate = true;
    }

    /// `CG_Particle_Bleed`.
    pub fn particle_bleed(
        &mut self,
        imp: &mut dyn CgameImport,
        shader: i32,
        start: Vec3,
        _dir: Vec3,
        flesh_entity: i32,
        duration: i32,
    ) {
        if shader == 0 {
            imp.print("CG_Particle_Bleed pshader == ZERO!\n");
        }
        let Some(i) = self.particles.allocate() else {
            return;
        };
        let height = (4 + self.rand() % 3) as f32;
        let roll = self.rand() % 179;
        let p = &mut self.particles.pool[i];
        p.time = self.cg.time as f32;
        p.alpha_velocity = 0.;
        p.alpha = 0.75;
        p.roll = roll;
        p.shader = shader;
        p.end_time = (self.cg.time + duration) as f32;
        p.start_fade = (self.cg.time + if flesh_entity != 0 { 0 } else { 100 }) as f32;
        p.width = 4.;
        p.height = 4.;
        p.end_width = height;
        p.end_height = height;
        p.kind = Kind::Smoke;
        p.origin = start;
        p.velocity = Vec3([0., 0., -20.]);
        p.acceleration = Vec3::ZERO;
        p.rotate = false;
        p.color = BLOOD_RED;
    }

    /// `CG_Particle_OilParticle`.
    pub fn particle_oil_particle(&mut self, imp: &mut dyn CgameImport, shader: i32, state: &EntityState) {
        if shader == 0 {
            imp.print("CG_Particle_OilParticle == ZERO!\n");
        }
        let Some(i) = self.particles.allocate() else {
            return;
        };
        let ratio = 1. - self.cg.time as f32 / (self.cg.time + state.time) as f32;
        let roll = self.rand() % 179;
        let p = &mut self.particles.pool[i];
        p.time = self.cg.time as f32;
        p.alpha_velocity = 0.;
        p.alpha = 0.75;
        p.roll = roll;
        p.shader = shader;
        p.end_time = (self.cg.time + 1500) as f32;
        p.start_fade = p.end_time;
        p.width = 1.;
        p.height = 3.;
        p.end_width = 1.;
        p.end_height = 3.;
        p.kind = Kind::Smoke;
        p.origin = state.origin;
        p.velocity = Vec3([
            state.origin2[0] * (16. * ratio),
            state.origin2[1] * (16. * ratio),
            state.origin2[2],
        ]);
        p.area = 1;
        p.acceleration = Vec3([0., 0., -20.]);
        p.rotate = false;
    }

    /// `CG_Particle_OilSlick`.
    pub fn particle_oil_slick(&mut self, imp: &mut dyn CgameImport, shader: i32, state: &EntityState) {
        if shader == 0 {
            imp.print("CG_Particle_OilSlick == ZERO!\n");
        }
        let Some(i) = self.particles.allocate() else {
            return;
        };
        let offset = 0.55 + self.crandom() * 0.5;
        let roll = self.rand() % 179;
        let p = &mut self.particles.pool[i];
        p.time = self.cg.time as f32;
        p.alpha_velocity = 0.;
        p.end_time = self.cg.time as f32
            + if state.angles2[2] != 0. {
                state.angles2[2]
            } else {
                60000.
            };
        p.start_fade = p.end_time;
        p.alpha = 0.75;
        p.roll = roll;
        p.shader = shader;
        let custom = state.angles2[0] != 0. || state.angles2[1] != 0.;
        p.width = if custom { state.angles2[0] } else { 8. };
        p.height = p.width;
        p.end_width = if custom { state.angles2[1] } else { 16. };
        p.end_height = p.end_width;
        p.kind = Kind::FlatScaleUp;
        p.area = 1;
        p.origin = state.origin;
        p.origin[2] += offset;
        p.velocity = Vec3::ZERO;
        p.acceleration = Vec3::ZERO;
        p.rotate = false;
    }

    /// `CG_ParticleSparks`.
    pub fn particle_sparks(&mut self, origin: Vec3, vel: Vec3, duration: i32, x: f32, y: f32, speed: f32) {
        let Some(i) = self.particles.allocate() else {
            return;
        };
        let offset = Vec3([self.crandom() * x, self.crandom() * y, 0.]);
        let delta = Vec3([
            self.crandom() * 4.,
            self.crandom() * 4.,
            (20. + self.crandom() * 10.) * speed,
        ]);
        let accel = Vec3([self.crandom() * 4., self.crandom() * 4., 0.]);
        let p = &mut self.particles.pool[i];
        p.time = self.cg.time as f32;
        p.alpha_velocity = 0.;
        p.end_time = (self.cg.time + duration) as f32;
        p.start_fade = (self.cg.time + duration / 2) as f32;
        p.color = EMISSIVE_FADE;
        p.alpha = 0.4;
        p.height = 0.5;
        p.width = 0.5;
        p.end_height = 0.5;
        p.end_width = 0.5;
        p.shader = self.cgs.media.tracer_shader;
        p.kind = Kind::Smoke;
        p.origin = origin + offset;
        p.velocity = vel + delta;
        p.acceleration = accel;
    }

    /// `CG_ParticleMisc`.
    pub fn particle_misc(
        &mut self,
        imp: &mut dyn CgameImport,
        shader: i32,
        origin: Vec3,
        size: i32,
        duration: i32,
        _alpha: f32,
    ) {
        if shader == 0 {
            imp.print("CG_ParticleImpactSmokePuff pshader == ZERO!\n");
        }
        let Some(i) = self.particles.allocate() else {
            return;
        };
        let roll = self.rand() % 179;
        let p = &mut self.particles.pool[i];
        p.time = self.cg.time as f32;
        p.alpha_velocity = 0.;
        p.alpha = 1.;
        p.roll = roll;
        p.shader = shader;
        p.end_time = if duration > 0 {
            self.cg.time + duration
        } else {
            duration
        } as f32;
        p.start_fade = self.cg.time as f32;
        p.width = size as f32;
        p.height = p.width;
        p.end_width = p.width;
        p.end_height = p.width;
        p.kind = Kind::Sprite;
        p.origin = origin;
        p.rotate = false;
    }

    /// `CG_NewParticleArea`.
    pub fn new_particle_area(&mut self, imp: &mut dyn CgameImport, num: usize) -> bool {
        use q3_shared::strings::{atof, atoi};
        let spec = self.config_string(num);
        if spec.is_empty() {
            return false;
        }
        let mut parser = q3_shared::parse::Parser::new("particle area", spec);
        let kind = atoi(parser.parse());
        let range = [256., 128., 64., 32., 8., 16., 32., 64.]
            .get(kind as usize)
            .copied()
            .unwrap_or(0.);
        let origin = Vec3(std::array::from_fn(|_| atof(parser.parse())));
        let target = Vec3(std::array::from_fn(|_| atof(parser.parse())));
        let count = atoi(parser.parse());
        let turbulent = atoi(parser.parse()) != 0;
        let area = atoi(parser.parse());
        for _ in 0..count {
            if kind >= 4 {
                self.particle_bubble(
                    imp,
                    self.cgs.media.water_bubble_shader,
                    origin,
                    target,
                    turbulent,
                    range,
                    area,
                );
            } else {
                self.particle_snow(
                    imp,
                    self.cgs.media.water_bubble_shader,
                    origin,
                    target,
                    turbulent,
                    range,
                    area,
                );
            }
        }
        true
    }

    /// `CG_SnowLink`.
    pub fn snow_link(&mut self, state: &EntityState, on: bool) {
        for &i in &self.particles.active {
            let p = &mut self.particles.pool[i];
            if matches!(p.kind, Kind::Snow | Kind::SnowTurbulent) && p.area == state.frame {
                p.linked = on;
            }
        }
    }

    /// `CG_OilSlickRemove`.
    pub fn oil_slick_remove(&mut self, _state: &EntityState) {
        for &i in &self.particles.active {
            let p = &mut self.particles.pool[i];
            if p.kind == Kind::FlatScaleUp && p.area == 1 {
                p.end_time = (self.cg.time + 100) as f32;
                p.start_fade = p.end_time;
                p.kind = Kind::FlatFade;
            }
        }
    }

    /// `ValidBloodPool`. ioq3 fix: use integer offsets for the four corner traces.
    fn valid_blood_pool(&self, imp: &mut dyn CgameImport, start: Vec3) -> Q3Result<bool> {
        let normal = Vec3([0., 0., 1.]);
        let (_, right, up) = angle_vectors(vec_to_angles(normal));
        let center = start + normal * 0.5;
        for x in [-8, 8] {
            for y in [-8, 8] {
                let pos = center + right * x as f32 + up * y as f32;
                let hit = self.trace(
                    imp,
                    pos,
                    Vec3::ZERO,
                    Vec3::ZERO,
                    pos - normal,
                    -1,
                    q3_shared::surfaceflags::CONTENTS_SOLID,
                )?;
                if hit.entity_num < q3_shared::ENTITYNUM_WORLD || hit.startsolid || hit.fraction >= 1. {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// `CG_BloodPool`.
    pub fn blood_pool(
        &mut self,
        imp: &mut dyn CgameImport,
        _le: &LocalEntity,
        shader: i32,
        hit: &q3_shared::state::Trace,
    ) -> Q3Result<()> {
        if shader == 0 {
            imp.print("CG_BloodPool pshader == ZERO!\n");
        }
        if self.particles.free.is_empty() || !self.valid_blood_pool(imp, hit.endpos)? {
            return Ok(());
        }
        let i = self.particles.allocate().unwrap();
        let size = 0.4 + self.random() * 0.6;
        let roll = self.rand() % 179;
        let p = &mut self.particles.pool[i];
        p.time = self.cg.time as f32;
        p.end_time = (self.cg.time + 3000) as f32;
        p.start_fade = p.end_time;
        p.alpha = 0.75;
        p.alpha_velocity = 0.;
        p.roll = roll;
        p.shader = shader;
        p.width = 8. * size;
        p.height = p.width;
        p.end_width = 16. * size;
        p.end_height = p.end_width;
        p.kind = Kind::FlatScaleUp;
        p.origin = hit.endpos;
        p.velocity = Vec3::ZERO;
        p.acceleration = Vec3::ZERO;
        p.rotate = false;
        p.color = BLOOD_RED;
        Ok(())
    }

    /// `CG_ParticleBloodCloud`.
    pub fn particle_blood_cloud(&mut self, _state: &EntityState, origin: Vec3, dir: Vec3) {
        let count = (dir.length() / 32.).max(1.).ceil() as i32;
        for _ in 0..count {
            let Some(i) = self.particles.allocate() else {
                return;
            };
            let end = (self.cg.time + 350) as f32 + self.crandom() * 100.;
            let roll = self.rand() % 179;
            let p = &mut self.particles.pool[i];
            p.time = self.cg.time as f32;
            p.alpha = 0.75;
            p.alpha_velocity = 0.;
            p.roll = roll;
            p.shader = self.cgs.media.smoke_puff_shader;
            p.end_time = end;
            p.start_fade = p.time;
            p.width = 32.;
            p.height = 32.;
            p.end_width = 32.;
            p.end_height = 32.;
            p.kind = Kind::Smoke;
            p.origin = origin;
            p.velocity = Vec3([0., 0., -1.]);
            p.acceleration = Vec3::ZERO;
            p.rotate = false;
            p.color = BLOOD_RED;
        }
    }

    /// `CG_ParticleDust`.
    pub fn particle_dust(&mut self, _state: &EntityState, origin: Vec3, dir: &mut Vec3) {
        *dir = -*dir;
        let len = dir.length();
        let count = (len / 32.).max(1.).ceil() as i32;
        let (forward, _, _) = angle_vectors(vec_to_angles(*dir));
        let mut point = origin;
        for _ in 0..count {
            point += forward * 32.;
            let Some(i) = self.particles.allocate() else {
                return;
            };
            let duration = if len != 0. {
                (self.cg.time + 4500) as f32 + self.crandom() * 3500.
            } else {
                (self.cg.time + 750) as f32 + self.crandom() * 500.
            };
            let vel = Vec3([self.crandom() * 6., self.crandom() * 6., self.random() * 20.]);
            // The original samples horizontal acceleration, then clears the acceleration vector.
            self.crandom();
            self.crandom();
            let roll = self.rand() % 179;
            let p = &mut self.particles.pool[i];
            p.time = self.cg.time as f32;
            p.alpha = 0.75;
            p.alpha_velocity = 0.;
            p.roll = roll;
            p.shader = self.cgs.media.smoke_puff_shader;
            p.end_time = duration;
            p.start_fade = p.time;
            p.width = if len != 0. { 32. } else { 32. * 0.2 };
            p.height = p.width;
            p.end_width = if len != 0. { 96. } else { 16. };
            p.end_height = p.end_width;
            p.kind = Kind::Smoke;
            p.origin = point;
            p.velocity = vel;
            p.acceleration = Vec3::ZERO;
            p.rotate = false;
        }
    }
}
