//! Wall marks (port of the first part of `code/cgame/cg_marks.c`; the
//! particle system that follows it in the same file is `particles.rs`).

use q3_common::error::Q3Result;
use q3_shared::math::Vec3;

use crate::CgameImport;
use crate::local::*;

/// Oldest polygons come first. All fragments from one impact share a timestamp.
#[derive(Debug, Clone, Default)]
pub struct MarkPolys {
    polys: std::collections::VecDeque<MarkPoly>,
}

impl Cg {
    /// `CG_InitMarkPolys`: this is called at startup and for tournament
    /// restarts.
    pub fn init_mark_polys(&mut self) {
        self.marks.polys.clear();
    }

    /// `CG_ImpactMark`: `origin` should be a point within a unit of the
    /// plane, `dir` should be the plane normal. Temporary marks will not
    /// be stored or randomly oriented, but immediately passed to the
    /// renderer.
    #[allow(clippy::too_many_arguments)]
    pub fn impact_mark(
        &mut self,
        imp: &mut dyn CgameImport,
        mark_shader: i32,
        origin: Vec3,
        dir: Vec3,
        orientation: f32,
        r: f32,
        g: f32,
        b: f32,
        a: f32,
        alpha_fade: bool,
        radius: f32,
        temporary: bool,
    ) -> Q3Result<()> {
        use q3_shared::{
            math::{perpendicular_vector, rotate_point_around_vector},
            tr_types::MarkFragment,
        };
        if self.cv.cg_add_marks.integer == 0 {
            return Ok(());
        }
        if radius <= 0. {
            return Err(q3_common::error::ComError::drop("CG_ImpactMark: non-positive radius"));
        }
        let (normal, len) = dir.normalized();
        if len == 0. {
            return Ok(());
        }
        let v = rotate_point_around_vector(normal, perpendicular_vector(normal), orientation);
        let u = normal.cross(v);
        let corners = [
            origin - u * radius - v * radius,
            origin + u * radius - v * radius,
            origin + u * radius + v * radius,
            origin - u * radius + v * radius,
        ];
        let mut points = [Vec3::ZERO; 384];
        let mut fragments = [MarkFragment::default(); 128];
        let count = imp.cm_mark_fragments(&corners, dir * (-20.), &mut points, &mut fragments);
        let color = [r, g, b, a];
        for fragment in fragments.iter().take(count.max(0) as usize) {
            let first = fragment.first_point as usize;
            let count = (fragment.num_points.max(0) as usize).min(MAX_VERTS_ON_POLY);
            let Some(vertices) = points.get(first..first.saturating_add(count)) else {
                continue;
            };
            if count < 3 {
                continue;
            }
            let mut poly = MarkPoly {
                time: self.cg.time,
                mark_shader,
                alpha_fade,
                color,
                num_verts: count,
                ..Default::default()
            };
            for (vert, &point) in poly.verts.iter_mut().zip(vertices) {
                let delta = point - origin;
                vert.xyz = point;
                vert.st = [0.5 + delta.dot(u) * 0.5 / radius, 0.5 + delta.dot(v) * 0.5 / radius];
                vert.modulate = color.map(|c| (255. * c) as u8);
            }
            if temporary {
                imp.r_add_poly_to_scene(mark_shader, &poly.verts[..count])?;
            } else {
                if self.marks.polys.len() == MAX_MARK_POLYS {
                    let oldest = self.marks.polys[0].time;
                    while self.marks.polys.front().is_some_and(|p| p.time == oldest) {
                        self.marks.polys.pop_front();
                    }
                }
                self.marks.polys.push_back(poly);
            }
        }
        Ok(())
    }

    /// `CG_AddMarks`.
    pub fn add_marks(&mut self, imp: &mut dyn CgameImport) -> Q3Result<()> {
        if self.cv.cg_add_marks.integer == 0 {
            return Ok(());
        }
        let now = self.cg.time;
        self.marks.polys.retain(|m| now - m.time <= 10000);
        for m in self.marks.polys.iter_mut().rev() {
            let age = now - m.time;
            let fade = ((10000 - age) as f32 / 1000.).clamp(0., 1.);
            let energy = if m.mark_shader == self.cgs.media.energy_mark_shader {
                (450. * (1. - age as f32 / 3000.) / 255.).clamp(0., 1.)
            } else {
                1.
            };
            for v in &mut m.verts[..m.num_verts] {
                for (dst, c) in v.modulate[..3].iter_mut().zip(m.color) {
                    *dst = (255. * c * if m.alpha_fade { energy } else { energy.min(fade) }) as u8;
                }
                v.modulate[3] = (255. * m.color[3] * if m.alpha_fade { fade } else { 1. }) as u8;
            }
            imp.r_add_poly_to_scene(m.mark_shader, &m.verts[..m.num_verts])?;
        }
        Ok(())
    }
}
