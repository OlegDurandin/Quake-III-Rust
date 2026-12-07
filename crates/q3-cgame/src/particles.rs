//! The particle system. Retail baseq3 compiles the copy at the end of
//! `code/cgame/cg_marks.c` (cg_particles.c isn't in cgame.q3asm); this is
//! a port of that copy.

use q3_common::error::Q3Result;
use q3_shared::math::Vec3;

use crate::CgameImport;
use crate::local::*;

/// The particle system's globals (`particles`, `active_particles`,
/// `free_particles`, `shaderAnims`, `oldtime`, `initparticles`, ...).
#[derive(Debug, Clone, Default)]
pub struct Particles {
    /// `initparticles`.
    pub initparticles: bool,
    frames: [i32; 23],
    active: Vec<ExplosionParticle>,
}
#[derive(Clone, Debug)]
struct ExplosionParticle {
    origin: Vec3,
    velocity: Vec3,
    start: i32,
    duration: i32,
    rotation: i32,
    start_size: f32,
    end_size: f32,
}

impl Cg {
    /// `CG_ClearParticles`.
    pub fn clear_particles(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        self.particles.active.clear();
        for (i, h) in self.particles.frames.iter_mut().enumerate() {
            *h = imp.r_register_shader(&format!("explode1{}", i + 1))?;
        }
        self.particles.initparticles = true;
        Ok(())
    }

    /// `CG_AddParticles`.
    pub fn add_particles(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        self.particles.active.retain(|p| self.cg.time - p.start <= p.duration);
        for p in self.particles.active.iter().rev() {
            let elapsed = (self.cg.time - p.start).max(0);
            let ratio = (elapsed as f32 / p.duration as f32).min(0.9999);
            let origin = p.origin + p.velocity * (elapsed as f32 * 0.001);
            let radius = p.start_size + (p.end_size - p.start_size) * ratio;
            if (self.snap().ps.origin - origin).length() < radius / 1.5 {
                continue;
            }
            let shader = self.particles.frames[(ratio * 23.) as usize];
            if shader == 0 {
                continue;
            }
            let axis = self.cg.refdef.viewaxis;
            let (right, up) = if p.rotation == 0 {
                (axis[1], axis[2])
            } else {
                let mut angles = q3_shared::math::vec_to_angles(axis[0]);
                angles[2] += p.rotation as f32;
                let (_, right, up) = q3_shared::math::angle_vectors(angles);
                (right, up)
            };
            let verts = [[0., 0.], [0., 1.], [1., 1.], [1., 0.]].map(|st| q3_shared::tr_types::PolyVert {
                xyz: origin + right * ((2. * st[0] - 1.) * radius) + up * ((2. * st[1] - 1.) * radius),
                st,
                modulate: [255; 4],
            });
            imp.r_add_poly_to_scene(shader, &verts)?;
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
            return Err(q3_common::error::ComError::drop(format!(
                "Unknown particle animation {anim_str}"
            )));
        }
        if !self.particles.initparticles {
            self.clear_particles(imp)?;
        }
        if self.particles.active.len() < 1024 && duration != 0 {
            let rotation = if duration < 0 {
                0
            } else {
                (self.crandom() * 179.) as i32
            };
            self.particles.active.push(ExplosionParticle {
                origin,
                velocity: vel,
                start: self.cg.time,
                duration: duration.saturating_abs(),
                rotation,
                start_size: size_start as f32,
                end_size: size_end as f32,
            });
        }
        Ok(())
    }
}
