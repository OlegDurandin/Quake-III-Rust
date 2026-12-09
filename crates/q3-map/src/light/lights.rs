use super::*;
use crate::bsp::winding::{clip_winding_epsilon, winding_area, winding_center};
#[derive(Default)]
pub(super) struct Light {
    pub origin: Vec3,
    pub normal: Vec3,
    pub color: Vec3,
    pub photons: i32,
    pub linear: bool,
    pub cone: Option<f32>,
    pub area: Option<Winding>,
    pub dist: f32,
    pub two: bool,
    pub emit: Vec3,
}
/// `SubdivideAreaLight`.
fn subdivide(
    out: &mut Vec<Light>,
    s: &ShaderInfo,
    w: Winding,
    normal: Vec3,
    scale: f32,
    splash: bool,
) -> Result<()> {
    let (mut lo, mut hi) = crate::mathlib::clear_bounds();
    for &v in &w.p {
        crate::mathlib::add_point_to_bounds(v, &mut lo, &mut hi)
    }
    let size = if s.light_subdivide > 0. {
        s.light_subdivide
    } else {
        999.
    };
    for i in 0..3 {
        if hi[i] - lo[i] > size {
            let mut axis = Vec3::ZERO;
            axis[i] = 1.;
            let (a, b) = clip_winding_epsilon(&w, axis, (hi[i] + lo[i]) * 0.5, 0.1)?;
            for part in [a, b].into_iter().flatten() {
                subdivide(out, s, part, normal, scale, false)?
            }
            return Ok(());
        }
    }
    let area = winding_area(&w);
    if area <= 0. || area > 20_000_000. {
        return Ok(());
    }
    let center = winding_center(&w);
    let origin = center + normal;
    let photons = (s.value as f32 * area * scale) as i32;
    out.push(Light {
        origin,
        dist: dot(center, normal),
        normal,
        photons,
        color: s.color,
        emit: s.color * (s.value as f32 * 3. * scale),
        area: Some(w),
        two: s.contents & CONTENTS_FOG != 0,
        ..Default::default()
    });
    if splash && s.backsplash_fraction > 0. {
        out.push(Light {
            origin: vma(origin, s.backsplash_distance, normal),
            photons: (photons as f32 * s.backsplash_fraction) as i32,
            color: s.color,
            ..Default::default()
        })
    }
    Ok(())
}
/// `FindTargetEntity`.
fn find_target_entity<'a>(entities: &'a [Entity], name: &str) -> Option<&'a Entity> {
    entities
        .iter()
        .find(|e| e.value_for_key("targetname") == name)
}
impl Context<'_> {
    /// `CreateSurfaceLights`.
    pub fn surface_lights(&mut self) -> Result<()> {
        for (i, ds) in self.b.surfaces.iter().enumerate() {
            let si = &self.materials[ds.shader_num as usize].info;
            if si.value == 0 {
                continue;
            }
            let s = self.tr.surfaces[i].as_ref();
            if si.autosprite {
                let points = if let Some(s) = s {
                    let Some(f) = s.facets.first() else { continue };
                    f.points.clone()
                } else {
                    verts(self.b, ds).iter().map(|v| Vec3(v.xyz)).collect()
                };
                if points.len() != 4 {
                    continue;
                }
                self.lights.push(Light {
                    origin: (points[0] + points[1] + points[2] + points[3]) * 0.25,
                    color: si.color,
                    photons: (si.value as f32 * self.o.point) as i32,
                    ..Default::default()
                });
                continue;
            }
            for back in 0..=u8::from(si.two_sided) {
                let mut add = |mut points: Vec<Vec3>, mut n: Vec3| {
                    if back != 0 {
                        points.reverse();
                        n = -n
                    }
                    subdivide(
                        &mut self.lights,
                        si,
                        Winding::new(points),
                        n,
                        self.o.area,
                        true,
                    )
                };
                if let Some(s) = s {
                    for f in &s.facets {
                        add(f.points.clone(), f.plane.n)?
                    }
                } else {
                    add(
                        verts(self.b, ds).iter().map(|v| Vec3(v.xyz)).collect(),
                        Vec3(ds.lightmap_vecs[2]),
                    )?
                }
            }
        }
        Ok(())
    }
    /// `CreateEntityLights`, `FindTargetEntity`.
    pub fn entity_lights(&mut self, ents: &[Entity]) {
        for e in ents {
            if !e.value_for_key("classname").starts_with("light") {
                continue;
            }
            let origin = e.vector_for_key("origin");
            let mut l = Light {
                origin,
                color: if e.value_for_key("_color").is_empty() {
                    Vec3([1.; 3])
                } else {
                    crate::mathlib::color_normalize(e.vector_for_key("_color")).0
                },
                linear: e.float_for_key("spawnflags") as i32 & 1 != 0,
                ..Default::default()
            };
            let power = [e.float_for_key("light"), e.float_for_key("_light"), 300.]
                .into_iter()
                .find(|&v| v != 0.)
                .unwrap();
            l.photons = (power * self.o.point) as i32;
            let target = e.value_for_key("target");
            if !target.is_empty()
                && let Some(t) = find_target_entity(ents, target)
            {
                let (n, d) = vector_normalize(t.vector_for_key("origin") - origin);
                let radius = e.float_for_key("radius");
                l.normal = n;
                l.cone = Some(
                    ((if radius == 0. { 64. } else { radius }) + 16.)
                        / (if d == 0. { 64. } else { d }),
                );
            }
            self.lights.push(l)
        }
    }
    /// `SunToPoint`.
    pub fn sun_point(&self, p: Vec3, w: &mut Work) -> Vec3 {
        if !self.sky.is_empty() {
            let end = vma(p, 2. * MAX_WORLD_COORD as f32, self.sun);
            let hit = self.tr.trace(self, p, end, true, w);
            if self
                .sky
                .iter()
                .any(|(a, b)| (0..3).all(|i| hit.pos[i] >= a[i] && hit.pos[i] <= b[i]))
            {
                return self.sun_color * self.tr.trace(self, p, hit.pos, true, w).filter;
            }
        }
        Vec3::ZERO
    }
    /// `SunToPlane`.
    fn sun_to_plane(&self, p: Vec3, n: Vec3, color: Vec3, w: &mut Work) -> Vec3 {
        let angle = dot(n, self.sun);
        if self.sky.is_empty() || angle <= 0. {
            return color;
        }
        vma(color, angle, self.sun_point(p, w))
    }
    /// `LightingAtSample`.
    pub fn sample(&self, p: Vec3, n: Vec3, test: bool, force: bool, w: &mut Work) -> Vec3 {
        let mut color = self.ambient;
        for l in &self.lights {
            if dot(l.origin, n) - dot(n, p) < 0. {
                continue;
            }
            let filter = |w: &mut Work| {
                if test && !self.o.notrace {
                    let hit = self.tr.trace(self, p, l.origin, false, w);
                    if hit.solid { 0. } else { hit.filter }
                } else {
                    1.
                }
            };
            if let Some(poly) = &l.area {
                let d = dot(p, l.normal) - l.dist;
                if !l.two && d < -1. {
                    continue;
                }
                let f = filter(w);
                if f == 0. {
                    continue;
                }
                let pos = if d.abs() < 8. {
                    vma(p, 8. - d, l.normal)
                } else {
                    p
                };
                let mut factor = form_factor(pos, n, poly);
                if l.two {
                    factor = factor.abs()
                }
                if factor > 0. {
                    color = ma(color, f, l.emit * factor)
                }
                continue;
            }
            let delta = l.origin - p;
            let (dir, d) = vector_normalize(delta);
            let d = d.max(16.);
            let angle = dot(n, dir);
            let add = if let Some(cone) = l.cone {
                let depth = -dot(delta, l.normal);
                if depth < 0. {
                    continue;
                }
                let radius = cone * depth;
                let r = vector_length(p - vma(l.origin, depth, l.normal)) as f32;
                if r >= radius {
                    continue;
                }
                l.photons as f32 / (d * d) * angle * ((radius - r) / 32.).min(1.)
            } else if l.linear {
                (angle * l.photons as f32).mul_add(1. / 8000., -d)
            } else {
                l.photons as f32 / (d * d) * angle
            };
            if add > 1. {
                let f = filter(w);
                color = ma(color, f, l.color * add)
            }
        }
        if test || force {
            color = self.sun_to_plane(p, n, color, w)
        }
        color
    }
}
/// `PointToPolygonFormFactor`.
fn form_factor(p: Vec3, n: Vec3, w: &Winding) -> f32 {
    let Some(&first) = w.p.first() else { return 0. };
    let first = vector_normalize(first - p).0;
    let mut a = first;
    let mut total = 0.;
    for b in
        w.p.iter()
            .skip(1)
            .map(|&v| vector_normalize(v - p).0)
            .chain(std::iter::once(first))
    {
        let (normal, len) = vector_normalize(cross(a, b));
        if f64::from(len) >= 0.0001 {
            let angle = f64::from(dot(a, b).clamp(-1., 1.)).acos() as f32;
            total = dot(n, normal).mul_add(angle, total);
            if f64::from(total.abs()) > 6.3 {
                return 0.;
            }
        }
        a = b
    }
    (f64::from(total) / (2. * 3.141592657)) as f32
}
impl Context<'_> {
    /// `LightContributionToPoint`.
    pub fn contribution(&self, l: &Light, p: Vec3, w: &mut Work) -> Option<Vec3> {
        let delta = l.origin - p;
        if let Some(poly) = &l.area {
            if !l.two && dot(p, l.normal) - l.dist < 1. {
                return None;
            }
            if self.tr.trace(self, p, l.origin, false, w).solid {
                return None;
            }
            let (n, d) = vector_normalize(delta);
            if d == 0. {
                return None;
            }
            let mut f = form_factor(p, n, poly);
            if l.two {
                f = f.abs()
            }
            return (f > 0.).then(|| l.emit * f);
        }
        let d = (vector_length(delta) as f32).max(16.);
        let add = if l.linear {
            (l.photons as f32).mul_add(1. / 8000., -d)
        } else {
            l.photons as f32 / (d * d)
        };
        (add > 1. && !self.tr.trace(self, p, l.origin, false, w).solid).then(|| l.color * add)
    }
}
