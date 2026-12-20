use super::*;
use crate::bsp::mesh::{subdivide_mesh_quads, transpose_mesh};
/// `ColorToBytes`.
pub(super) fn color_bytes(mut c: Vec3) -> [u8; 3] {
    let max = c[0].max(c[1]).max(c[2]);
    if max > 255. {
        c *= 255. / max
    }
    c.0.map(|x| x as u8)
}
/// `LinearSubdivideMesh`. Keep both end samples exactly on the patch edge.
fn linear_subdivide(m: Mesh) -> Mesh {
    let mut out = Mesh {
        width: m.width * 2,
        height: m.height,
        verts: Vec::with_capacity(m.verts.len() * 2),
    };
    for row in m.verts.chunks_exact(m.width) {
        out.verts.push(row[0]);
        for v in row.windows(2) {
            for t in [0.25, 0.75] {
                let mut sample = v[0];
                let blend = |a: [f32; 3], b: [f32; 3]| {
                    std::array::from_fn(|i| {
                        ((1. - t) * f64::from(a[i]) + t * f64::from(b[i])) as f32
                    })
                };
                sample.xyz = blend(v[0].xyz, v[1].xyz);
                sample.normal = vector_normalize(Vec3(blend(v[0].normal, v[1].normal))).0.0;
                out.verts.push(sample)
            }
        }
        out.verts.push(row[m.width - 1])
    }
    out
}
impl Context<'_> {
    /// `SetupGrid`. Our extension, as q3map2's: worldspawn's `_gridscale`
    /// scales the grid's light (ambient and directed) and
    /// `_gridambientscale` its ambient on top, for models that come out
    /// brighter than the world around them.
    pub fn grid(&self, world: &Entity) -> Result<Vec<u8>> {
        let key = |k: &str| {
            let v = world.value_for_key(k);
            if v.is_empty() { 1.0 } else { v.trim().parse::<f32>().unwrap_or(1.0).max(0.0) }
        };
        let (scale, ambient_scale) = (key("_gridscale"), key("_gridambientscale"));
        let size = if world.value_for_key("gridsize").is_empty() {
            Vec3([64., 64., 128.])
        } else {
            world.vector_for_key("gridsize")
        };
        if size.0.iter().any(|&v| !v.is_finite() || v <= 0.) {
            return Err(Error("invalid gridsize".into()));
        }
        let model = self.b.models[0];
        let lo = Vec3(std::array::from_fn(|i| {
            size[i] * (model.mins[i] / size[i]).ceil()
        }));
        let bounds: [usize; 3] = std::array::from_fn(|i| {
            ((size[i] * (model.maxs[i] / size[i]).floor() - lo[i]) / size[i] + 1.) as usize
        });
        let count = bounds
            .iter()
            .try_fold(1usize, |a, b| a.checked_mul(*b))
            .filter(|n| *n < MAX_MAP_LIGHTGRID / 8)
            .ok_or_else(|| Error("MAX_MAP_LIGHTGRID".into()))?;
        if self.o.nogrid {
            let mut old = self.b.light_grid.clone();
            old.resize(8 * count, 0);
            return Ok(old);
        }
        let data = parallel(self.o.threads, count, |i| {
            let v = [
                i % bounds[0],
                (i / bounds[0]) % bounds[1],
                i / (bounds[0] * bounds[1]),
            ];
            self.trace_grid(
                Vec3(std::array::from_fn(|k| (v[k] as f32).mul_add(size[k], lo[k]))),
                scale,
                ambient_scale,
            )
        });
        Ok(data.into_iter().flatten().collect())
    }
    /// `TraceGrid`, its light times `scale` (the ambient also times
    /// `ambient_scale`) before it is clamped to bytes.
    fn trace_grid(&self, mut p: Vec3, scale: f32, ambient_scale: f32) -> [u8; 8] {
        if self.tr.in_solid(p, 0) {
            let base = p;
            let candidate = [9., 18.]
                .into_iter()
                .flat_map(|step| {
                    (0..8).map(move |bits| {
                        Vec3(std::array::from_fn(|k| {
                            base[k] + if bits & (1 << k) != 0 { step } else { -step }
                        }))
                    })
                })
                .find(|&v| !self.tr.in_solid(v, 0));
            let Some(v) = candidate else { return [0; 8] };
            p = v
        }
        let mut w = Work::default();
        // C assigns tw.patchshadows only after grid and vertex sampling.
        // Use the zero-initialized value here instead of reading stack storage.
        let mut all = vec![];
        let mut sum = Vec3::ZERO;
        for l in &self.lights {
            if let Some(c) = self.contribution(l, p, &mut w) {
                let d = vector_normalize(l.origin - p).0;
                all.push((d, c));
                sum = vma(sum, vector_length(c) as f32, d);
                if all.len() == 1023 {
                    break;
                }
            }
        }
        let c = self.sun_point(p, &mut w);
        let size = vector_length(c) as f32;
        if size > 0. {
            all.push((self.sun, c));
            sum = vma(sum, size, self.sun)
        }
        let n = vector_normalize(sum).0;
        let mut ambient = self.ambient;
        let mut directed = Vec3::ZERO;
        for (v, c) in all {
            let d = dot(v, n).max(0.);
            directed = vma(directed, d, c);
            ambient = vma(ambient, (0.25 * (1. - f64::from(d))) as f32, c)
        }
        ambient = vma(ambient, 0.25, directed);
        ambient *= scale * ambient_scale;
        directed *= scale;
        let mut out = [0; 8];
        out[..3].copy_from_slice(&color_bytes(ambient));
        out[3..6].copy_from_slice(&color_bytes(directed));
        out[6..].copy_from_slice(&crate::mathlib::normal_to_lat_long(vector_normalize(n).0));
        out
    }
    /// `VertexLighting`.
    fn vertex_lighting(
        &self,
        s: &DSurface,
        test: bool,
        force: bool,
        scale: f32,
        w: &mut Work,
    ) -> Vec<[u8; 3]> {
        verts(self.b, s)
            .iter()
            .map(|v| {
                let normal = if s.patch_width != 0 || s.surface_type == MST_TRIANGLE_SOUP {
                    v.normal
                } else {
                    s.lightmap_vecs[2]
                };
                let mut c = self.sample(Vec3(v.xyz), Vec3(normal), test, force, w);
                if scale >= 0. {
                    c *= scale
                }
                color_bytes(c)
            })
            .collect()
    }
    /// `TraceLtm`. Scratch samples are x-major, including in-place wide filtering.
    /// Returns the vertex colours and the luxels, row-major and still in
    /// floating point (`light_world` encodes them, after any `-bounce`).
    pub fn trace_ltm(&self, i: usize) -> Result<(Vec<[u8; 3]>, Vec<Vec3>)> {
        let s = &self.b.surfaces[i];
        let si = &self.materials[s.shader_num as usize].info;
        let mut w = Work::default();

        if s.surface_type == MST_TRIANGLE_SOUP {
            return Ok((
                self.vertex_lighting(s, !si.no_vertex_shadows, si.force_sun_light, 1., &mut w),
                vec![],
            ));
        }
        if s.lightmap_num == -1 {
            return Ok((vec![], vec![]));
        }
        let colors = if self.o.novertex {
            vec![]
        } else {
            self.vertex_lighting(
                s,
                si.vertex_shadows,
                si.force_sun_light,
                si.vertex_scale,
                &mut w,
            )
        };
        if s.lightmap_num < 0 {
            return Ok((colors, vec![]));
        }
        let (width, height) = (s.lightmap_width as usize, s.lightmap_height as usize);
        if width == 0 || height == 0 {
            return Ok((colors, vec![]));
        }
        if width > 128
            || height > 128
            || s.lightmap_x < 0
            || s.lightmap_y < 0
            || s.lightmap_x as usize + width > 128
            || s.lightmap_y as usize + height > 128
        {
            return Err(Error("invalid lightmap rectangle".into()));
        }
        let factor = if self.o.extra { 2 } else { 1 };
        let (sw, sh) = (width * factor, height * factor);
        let mut pixels = vec![Vec3::ZERO; sw * sh];
        let mut occ = vec![false; sw * sh];
        let [mut xdir, mut ydir, mut normal] = s.lightmap_vecs.map(Vec3);
        let mut origin = Vec3(s.lightmap_origin);
        w.patch = self.o.patch || si.patch_shadows;
        let mesh = if s.surface_type == MST_PATCH {
            let mesh = trace::patch_mesh(s, verts(self.b, s));
            let ssize = if si.lightmap_sample_size != 0 {
                si.lightmap_sample_size
            } else {
                self.o.sample
            };
            let mut mesh = subdivide_mesh_quads(
                &mesh,
                ssize as f32,
                128,
                &mut [0; 128],
                &mut [0; 128],
                &mut MeshTables::default(),
            )?;
            if (mesh.width, mesh.height) != (width, height) {
                return Err(Error("Mesh lightmap miscount".into()));
            }
            if self.o.extra {
                for _ in 0..2 {
                    mesh = transpose_mesh(linear_subdivide(mesh))
                }
            }
            Some(mesh)
        } else {
            if self.o.extra {
                xdir *= 0.5;
                ydir *= 0.5;
                origin = vma(vma(origin, -0.5, xdir), -0.5, ydir)
            }
            None
        };
        for x in 0..sw {
            for y in 0..sh {
                let base = if let Some(mesh) = &mesh {
                    let v = mesh.verts[y * sw + x];
                    normal = Vec3(v.normal);
                    (xdir, ydir) = make_normal_vectors(normal);
                    Vec3(v.xyz) + normal
                } else {
                    ma(ma(origin + normal, x as f32, xdir), y as f32, ydir)
                } + self.offset[i];
                let point = [
                    (0., 0.),
                    (-1., -1.),
                    (0., -1.),
                    (1., -1.),
                    (-1., 0.),
                    (1., 0.),
                    (-1., 1.),
                    (0., 1.),
                    (1., 1.),
                ]
                .into_iter()
                .map(|(a, b)| ma(ma(base, a / 16., xdir), b / 16., ydir))
                .find(|&p| self.o.notrace || !self.tr.in_solid(p, 0));
                if let Some(p) = point {
                    pixels[x * sh + y] = self.sample(p, normal, true, false, &mut w)
                        * self.dirt(p, normal, dirt::spin(i, x, y), &mut w)
                } else {
                    occ[x * sh + y] = true
                }
            }
        }
        if self.o.dump {
            print_occluded(&occ, sw, sh);
        }
        for x in 0..sw {
            for y in 0..sh {
                if occ[x * sh + y] {
                    let mut avg = Vec3::ZERO;
                    let mut count = 0;
                    for a in x.saturating_sub(1)..=(x + 1).min(sw - 1) {
                        for b in y.saturating_sub(1)..=(y + 1).min(sh - 1) {
                            if !occ[a * sh + b] {
                                avg += pixels[a * sh + b];
                                count += 1
                            }
                        }
                    }
                    if count > 0 {
                        pixels[x * sh + y] =
                            Vec3(avg.0.map(|v| (f64::from(v) / f64::from(count)) as f32))
                    }
                }
            }
        }
        if self.o.extra {
            for x in 0..width {
                for y in 0..height {
                    let a = 2 * x;
                    let b = 2 * y;
                    let at = |i: usize, j: usize| pixels[i * sh + j];
                    let mut c = at(a, b) + at(a, b + 1) + at(a + 1, b) + at(a + 1, b + 1);
                    let mut weight = 4.;
                    if self.o.wide {
                        if x > 0 {
                            for i in [a - 1, a - 2] {
                                c += at(i, b) + at(i, b + 1)
                            }
                            weight += 4.
                        }
                        if x + 1 < width {
                            for i in [a + 2, a + 3] {
                                c += at(i, b) + at(i, b + 1)
                            }
                            weight += 4.
                        }
                        if y > 0 {
                            for j in [b - 1, b - 2] {
                                c += at(a, j) + at(a + 1, j)
                            }
                            weight += 4.
                        }
                        if y + 1 < height {
                            for j in [b + 2, b + 3] {
                                c += at(a, j) + at(a + 1, j)
                            }
                            weight += 2.
                        }
                    }
                    pixels[x * sh + y] = Vec3(c.0.map(|v| v / weight))
                }
            }
        }
        let mut out = Vec::with_capacity(width * height);
        for y in 0..height {
            for x in 0..width {
                out.push(pixels[x * sh + y])
            }
        }
        Ok((colors, out))
    }
}

/// `PrintOccluded`. Emit a whole surface together even with multiple workers.
fn print_occluded(occluded: &[bool], width: usize, height: usize) {
    let mut image = String::from("\n");
    for y in 0..height {
        for x in 0..width {
            image.push(if occluded[x * height + y] { '1' } else { '0' });
        }
        image.push('\n');
    }
    print!("{image}");
}
