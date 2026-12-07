//! Wall marks (port of the first part of `code/cgame/cg_marks.c`; the
//! particle system that follows it in the same file is `particles.rs`).

use q3_common::error::Q3Result;
use q3_shared::math::Vec3;

use crate::CgameImport;
use crate::local::*;

/// Slot zero is the active-list sentinel.
#[derive(Debug, Clone, Default)]
pub struct MarkPolys {
    polys: Vec<MarkPoly>,
    free: usize,
}

impl Cg {
    /// `CG_InitMarkPolys`: this is called at startup and for tournament
    /// restarts.
    pub fn init_mark_polys(&mut self) {
        self.marks.polys = vec![MarkPoly::default(); MAX_MARK_POLYS + 1];
        for (i, poly) in self.marks.polys.iter_mut().enumerate().take(MAX_MARK_POLYS).skip(1) {
            poly.next_mark = i + 1;
        }
        self.marks.free = 1;
    }

    /// `CG_FreeMarkPoly`. ioq3 fix: reject an inactive polygon before unlinking it.
    fn free_mark_poly(&mut self, i: usize) -> Q3Result<()> {
        let pool = &mut self.marks;
        let mark = &pool.polys[i];
        let (prev, next) = (mark.prev_mark, mark.next_mark);
        if i == 0 || pool.polys[prev].next_mark != i || pool.polys[next].prev_mark != i {
            return Err(q3_common::error::ComError::drop("CG_FreeLocalEntity: not active"));
        }
        pool.polys[prev].next_mark = next;
        pool.polys[next].prev_mark = prev;
        pool.polys[i].next_mark = pool.free;
        pool.free = i;
        Ok(())
    }

    /// `CG_AllocMark`.
    fn alloc_mark(&mut self) -> Q3Result<usize> {
        if self.marks.free == 0 {
            let time = self.marks.polys[self.marks.polys[0].prev_mark].time;
            loop {
                let tail = self.marks.polys[0].prev_mark;
                if tail == 0 || self.marks.polys[tail].time != time {
                    break;
                }
                self.free_mark_poly(tail)?;
            }
        }
        let pool = &mut self.marks;
        let i = pool.free;
        pool.free = pool.polys[i].next_mark;
        let next = pool.polys[0].next_mark;
        pool.polys[i] = MarkPoly {
            next_mark: next,
            ..Default::default()
        };
        pool.polys[next].prev_mark = i;
        pool.polys[0].next_mark = i;
        Ok(i)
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
            return Err(q3_common::error::ComError::drop(
                "CG_ImpactMark called with <= 0 radius",
            ));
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
        let scale = 0.5 / radius;
        let color = [r, g, b, a];
        for fragment in fragments.iter().take(count.max(0) as usize) {
            let first = fragment.first_point as usize;
            let count = (fragment.num_points.max(0) as usize).min(MAX_VERTS_ON_POLY);
            let Some(vertices) = points.get(first..first.saturating_add(count)) else {
                continue;
            };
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
                vert.st = [0.5 + delta.dot(u) * scale, 0.5 + delta.dot(v) * scale];
                vert.modulate = color.map(|c| (255. * c) as i32 as u8);
            }
            if temporary {
                imp.r_add_poly_to_scene(mark_shader, &poly.verts[..count])?;
            } else {
                let i = self.alloc_mark()?;
                poly.prev_mark = self.marks.polys[i].prev_mark;
                poly.next_mark = self.marks.polys[i].next_mark;
                self.marks.polys[i] = poly;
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
        let mut next = self.marks.polys[0].next_mark;
        while next != 0 {
            let i = next;
            let m = &mut self.marks.polys[i];
            next = m.next_mark;
            let remaining = m.time + 10000 - now;
            if remaining < 0 {
                self.free_mark_poly(i)?;
                continue;
            }
            if m.mark_shader == self.cgs.media.energy_mark_shader {
                let fade = (450. - 450. * ((now - m.time) as f32 / 3000.)) as i32;
                if fade < 255 && m.verts[0].modulate[0] != 0 {
                    for v in &mut m.verts[..m.num_verts] {
                        for (dst, c) in v.modulate[..3].iter_mut().zip(m.color) {
                            *dst = (c * fade.max(0) as f32) as i32 as u8;
                        }
                    }
                }
            }
            if remaining < 1000 {
                let fade = 255 * remaining / 1000;
                for v in &mut m.verts[..m.num_verts] {
                    if m.alpha_fade {
                        v.modulate[3] = fade as u8;
                    } else {
                        for (dst, c) in v.modulate[..3].iter_mut().zip(m.color) {
                            *dst = (c * fade as f32) as i32 as u8;
                        }
                    }
                }
            }
            imp.r_add_poly_to_scene(m.mark_shader, &m.verts[..m.num_verts])?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exhausting_the_pool_recycles_every_fragment_of_the_oldest_mark() {
        let mut cg = Cg::new();
        cg.init_mark_polys();
        for n in 0..MAX_MARK_POLYS {
            let slot = cg.alloc_mark().unwrap();
            cg.marks.polys[slot].time = if n < 3 { 100 } else { 200 };
        }

        // CG_ImpactMark allocates one polygon per clipped fragment. Removing
        // just one would leave pieces of the oldest decal on the wall.
        let replacement = cg.alloc_mark().unwrap();
        cg.marks.polys[replacement].time = 300;
        let mut active = Vec::new();
        let mut i = cg.marks.polys[0].next_mark;
        while i != 0 {
            assert!(active.len() < MAX_MARK_POLYS);
            active.push(cg.marks.polys[i].time);
            i = cg.marks.polys[i].next_mark;
        }
        assert_eq!(active.len(), MAX_MARK_POLYS - 2);
        assert_eq!(active[0], 300);
        assert!(active[1..].iter().all(|&time| time == 200));
        assert_ne!(cg.marks.free, 0);
    }
}
