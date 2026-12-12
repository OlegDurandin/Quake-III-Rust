//! Sky boxes, cloud layers and the sun. Port of `tr_sky.c`. Group D.
//!
//! The polygon-to-box-side projection (`ClipSkyPolygon`, `AddSkyPolygon`)
//! and the vertex generation (`MakeSkyVec`) are free functions over
//! [`SkyModState`] so they can be tested without GL.

use q3_common::drop_error;
use q3_common::error::Q3Result;
use q3_shared::math::{Vec3, perpendicular_vector};

use crate::qgl;
use crate::tr_shade_calc::q_acos;
use crate::{CullType, SHADER_MAX_VERTEXES, Shader, TrRenderer, myftol};

/// `SKY_SUBDIVISIONS`.
pub const SKY_SUBDIVISIONS: usize = 8;
/// `HALF_SKY_SUBDIVISIONS`.
pub const HALF_SKY_SUBDIVISIONS: usize = SKY_SUBDIVISIONS / 2;

const HALF: i32 = HALF_SKY_SUBDIVISIONS as i32;

/// The statics of tr_sky.c.
#[derive(Debug, Clone, PartialEq)]
pub struct SkyModState {
    pub sky_mins: [[f32; 6]; 2],
    pub sky_maxs: [[f32; 6]; 2],
    pub sky_min: f32,
    pub sky_max: f32,
    /// `s_cloudTexCoords`.
    pub cloud_tex_coords: [[[[f32; 2]; SKY_SUBDIVISIONS + 1]; SKY_SUBDIVISIONS + 1]; 6],
    /// `s_cloudTexP`.
    pub cloud_tex_p: [[[f32; SKY_SUBDIVISIONS + 1]; SKY_SUBDIVISIONS + 1]; 6],
    /// `s_skyPoints`.
    pub sky_points: [[[f32; 4]; SKY_SUBDIVISIONS + 1]; SKY_SUBDIVISIONS + 1],
    /// `s_skyTexCoords`.
    pub sky_tex_coords: [[[f32; 2]; SKY_SUBDIVISIONS + 1]; SKY_SUBDIVISIONS + 1],
}

impl Default for SkyModState {
    fn default() -> Self {
        SkyModState {
            sky_mins: [[0.0; 6]; 2],
            sky_maxs: [[0.0; 6]; 2],
            sky_min: 0.0,
            sky_max: 0.0,
            cloud_tex_coords: [[[[0.0; 2]; SKY_SUBDIVISIONS + 1]; SKY_SUBDIVISIONS + 1]; 6],
            cloud_tex_p: [[[0.0; SKY_SUBDIVISIONS + 1]; SKY_SUBDIVISIONS + 1]; 6],
            sky_points: [[[0.0; 4]; SKY_SUBDIVISIONS + 1]; SKY_SUBDIVISIONS + 1],
            sky_tex_coords: [[[0.0; 2]; SKY_SUBDIVISIONS + 1]; SKY_SUBDIVISIONS + 1],
        }
    }
}

/// A vertex of the sky box: texture coordinates and position relative to
/// the view origin.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkyVertex {
    pub st: [f32; 2],
    pub xyz: [f32; 3],
}

/// A side of the sky box to draw ([`SkyModState::sky_box`]).
#[derive(Debug, Clone, PartialEq)]
pub struct SkyBoxSide {
    /// The index into `skyParms.outerbox` of the side's image.
    pub image: usize,
    /// The side's triangle strips, one per row of the subdivision grid.
    pub strips: Vec<Vec<SkyVertex>>,
}

/// `sky_clip`: the planes splitting space into the six box sides.
const SKY_CLIP: [[f32; 3]; 6] = [
    [1.0, 1.0, 0.0],
    [1.0, -1.0, 0.0],
    [0.0, -1.0, 1.0],
    [0.0, 1.0, 1.0],
    [1.0, 0.0, 1.0],
    [-1.0, 0.0, 1.0],
];

/// `vec_to_st` of `AddSkyPolygon`: s = [0]/[2], t = [1]/[2].
const VEC_TO_ST: [[i32; 3]; 6] = [
    [-2, 3, 1],
    [2, 3, -1],
    [1, 3, 2],
    [-1, 3, -2],
    [-2, -1, 3],
    [-2, 1, -3],
];

/// `st_to_vec` of `MakeSkyVec`: 1 = s, 2 = t, 3 = 2048.
const ST_TO_VEC: [[i32; 3]; 6] = [
    [3, -1, 2],
    [-3, 1, 2],
    [1, 3, 2],
    [-1, -3, 2],
    [-2, -1, 3], // 0 degrees yaw, look straight up
    [2, -1, -3], // look straight down
];

/// `sky_texorder`.
const SKY_TEXORDER: [usize; 6] = [0, 2, 1, 3, 4, 5];

/// `ON_EPSILON`: point on plane side epsilon.
const ON_EPSILON: f32 = 0.1;
/// `MAX_CLIP_VERTS`.
pub const MAX_CLIP_VERTS: usize = 64;

const SIDE_FRONT: u8 = 0;
const SIDE_BACK: u8 = 1;
const SIDE_ON: u8 = 2;

#[inline]
fn dot(a: &[f32; 3], b: &[f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// `vecs[ j ]` of the signed one-based index tables.
#[inline]
fn signed_component(v: &[f32; 3], j: i32) -> f32 {
    if j < 0 { -v[(-j - 1) as usize] } else { v[(j - 1) as usize] }
}

impl SkyModState {
    /// `ClearSkyBox`.
    pub fn clear_sky_box(&mut self) {
        for i in 0..6 {
            self.sky_mins[0][i] = 9999.0;
            self.sky_mins[1][i] = 9999.0;
            self.sky_maxs[0][i] = -9999.0;
            self.sky_maxs[1][i] = -9999.0;
        }
    }

    /// `AddSkyPolygon`: extends the bounds of the box side the polygon
    /// maps to.
    pub fn add_sky_polygon(&mut self, vecs: &[[f32; 3]]) {
        // decide which face it maps to
        let mut v = [0.0f32; 3];
        for p in vecs {
            v = [p[0] + v[0], p[1] + v[1], p[2] + v[2]];
        }
        let av = [v[0].abs(), v[1].abs(), v[2].abs()];
        let axis = if av[0] > av[1] && av[0] > av[2] {
            if v[0] < 0.0 { 1 } else { 0 }
        } else if av[1] > av[2] && av[1] > av[0] {
            if v[1] < 0.0 { 3 } else { 2 }
        } else if v[2] < 0.0 {
            5
        } else {
            4
        };

        // project new texture coords
        for p in vecs {
            let dv = signed_component(p, VEC_TO_ST[axis][2]);
            if (dv as f64) < 0.001 {
                continue; // don't divide by zero
            }
            let s = signed_component(p, VEC_TO_ST[axis][0]) / dv;
            let t = signed_component(p, VEC_TO_ST[axis][1]) / dv;

            if s < self.sky_mins[0][axis] {
                self.sky_mins[0][axis] = s;
            }
            if t < self.sky_mins[1][axis] {
                self.sky_mins[1][axis] = t;
            }
            if s > self.sky_maxs[0][axis] {
                self.sky_maxs[0][axis] = s;
            }
            if t > self.sky_maxs[1][axis] {
                self.sky_maxs[1][axis] = t;
            }
        }
    }

    /// `ClipSkyPolygon`: clips the polygon (relative to the view origin)
    /// against the box side planes from `stage` on, adding the pieces.
    /// ERR_DROP past `MAX_CLIP_VERTS`.
    pub fn clip_sky_polygon(&mut self, vecs: &[[f32; 3]], stage: usize) -> Q3Result<()> {
        let nump = vecs.len();
        if nump > MAX_CLIP_VERTS - 2 {
            drop_error!("ClipSkyPolygon: MAX_CLIP_VERTS");
        }
        if stage == 6 {
            // fully clipped, so draw it
            self.add_sky_polygon(vecs);
            return Ok(());
        }

        let mut front = false;
        let mut back = false;
        let norm = &SKY_CLIP[stage];
        let mut dists = [0.0f32; MAX_CLIP_VERTS];
        let mut sides = [0u8; MAX_CLIP_VERTS];
        for (i, v) in vecs.iter().enumerate() {
            let d = dot(v, norm);
            if d > ON_EPSILON {
                front = true;
                sides[i] = SIDE_FRONT;
            } else if d < -ON_EPSILON {
                back = true;
                sides[i] = SIDE_BACK;
            } else {
                sides[i] = SIDE_ON;
            }
            dists[i] = d;
        }

        if !front || !back {
            // not clipped
            return self.clip_sky_polygon(vecs, stage + 1);
        }

        // clip it
        sides[nump] = sides[0];
        dists[nump] = dists[0];
        let mut newv = [[[0.0f32; 3]; MAX_CLIP_VERTS]; 2];
        let mut newc = [0usize; 2];

        for i in 0..nump {
            let v = &vecs[i];
            let next = &vecs[(i + 1) % nump];
            match sides[i] {
                SIDE_FRONT => {
                    newv[0][newc[0]] = *v;
                    newc[0] += 1;
                }
                SIDE_BACK => {
                    newv[1][newc[1]] = *v;
                    newc[1] += 1;
                }
                _ => {
                    newv[0][newc[0]] = *v;
                    newc[0] += 1;
                    newv[1][newc[1]] = *v;
                    newc[1] += 1;
                }
            }

            if sides[i] == SIDE_ON || sides[i + 1] == SIDE_ON || sides[i + 1] == sides[i] {
                continue;
            }

            let d = dists[i] / (dists[i] - dists[i + 1]);
            for j in 0..3 {
                let e = v[j] + d * (next[j] - v[j]);
                newv[0][newc[0]][j] = e;
                newv[1][newc[1]][j] = e;
            }
            newc[0] += 1;
            newc[1] += 1;
        }

        // continue
        self.clip_sky_polygon(&newv[0][..newc[0]], stage + 1)?;
        self.clip_sky_polygon(&newv[1][..newc[1]], stage + 1)
    }

    /// `RB_ClipSkyPolygons`: projects the triangles of `xyz` / `indexes`
    /// (relative to `view_origin`) onto the box sides.
    pub fn clip_sky_polygons(
        &mut self,
        xyz: &[[f32; 4]],
        indexes: &[u32],
        view_origin: Vec3,
    ) -> Q3Result<()> {
        self.clear_sky_box();

        for tri in indexes.as_chunks::<3>().0 {
            let mut p = [[0.0f32; 3]; 3];
            for (j, &idx) in tri.iter().enumerate() {
                // ioq3-style bounds safety on the index data
                let Some(v) = xyz.get(idx as usize) else {
                    return Ok(());
                };
                p[j] = [v[0] - view_origin[0], v[1] - view_origin[1], v[2] - view_origin[2]];
            }
            self.clip_sky_polygon(&p, 0)?;
        }
        Ok(())
    }

    /// `MakeSkyVec`: the box point of side `axis` at `s`, `t` (-1 to 1) for
    /// a far plane at `z_far`, and its texture coordinates.
    pub fn make_sky_vec(&self, s: f32, t: f32, axis: usize, z_far: f32) -> ([f32; 2], [f32; 3]) {
        let box_size = (z_far as f64 / 1.75) as f32; // div sqrt(3)
        let b = [s * box_size, t * box_size, box_size];

        let mut out_xyz = [0.0f32; 3];
        for (j, o) in out_xyz.iter_mut().enumerate() {
            *o = signed_component(&b, ST_TO_VEC[axis][j]);
        }

        // avoid bilerp seam
        let mut s = ((s as f64 + 1.0) * 0.5) as f32;
        let mut t = ((t as f64 + 1.0) * 0.5) as f32;
        if s < self.sky_min {
            s = self.sky_min;
        } else if s > self.sky_max {
            s = self.sky_max;
        }

        if t < self.sky_min {
            t = self.sky_min;
        } else if t > self.sky_max {
            t = self.sky_max;
        }

        t = (1.0 - t as f64) as f32;

        ([s, t], out_xyz)
    }

    /// The `floor` / `ceil` snapping of the side bounds to the subdivision
    /// grid and the clamped subdivision ranges `(mins, maxs)` of `DrawSkyBox`
    /// / `FillCloudBox`; `None` if the side is empty.
    fn side_subdivisions(&mut self, i: usize, min_t: f32) -> Option<([i32; 2], [i32; 2])> {
        let h = HALF_SKY_SUBDIVISIONS as f32;
        for k in 0..2 {
            self.sky_mins[k][i] = ((self.sky_mins[k][i] * h) as f64).floor() as f32 / h;
            self.sky_maxs[k][i] = ((self.sky_maxs[k][i] * h) as f64).ceil() as f32 / h;
        }

        if self.sky_mins[0][i] >= self.sky_maxs[0][i] || self.sky_mins[1][i] >= self.sky_maxs[1][i]
        {
            return None;
        }

        let mut mins = [myftol(self.sky_mins[0][i] * h), myftol(self.sky_mins[1][i] * h)];
        let mut maxs = [myftol(self.sky_maxs[0][i] * h), myftol(self.sky_maxs[1][i] * h)];

        let clamp_s = |v: &mut i32| {
            *v = (*v).clamp(-HALF, HALF);
        };
        let clamp_t = |v: &mut i32| {
            if (*v as f32) < min_t {
                *v = min_t as i32;
            } else if *v > HALF {
                *v = HALF;
            }
        };
        clamp_s(&mut mins[0]);
        clamp_t(&mut mins[1]);
        clamp_s(&mut maxs[0]);
        clamp_t(&mut maxs[1]);
        Some((mins, maxs))
    }

    /// The vertex grid of `DrawSkyBox` for side `i`: fills `sky_points`
    /// and `sky_tex_coords` and returns the subdivision ranges.
    pub fn sky_box_side(&mut self, i: usize, z_far: f32) -> Option<([i32; 2], [i32; 2])> {
        let (mins, maxs) = self.side_subdivisions(i, -(HALF as f32))?;

        //
        // iterate through the subdivisions
        //
        for t in (mins[1] + HALF)..=(maxs[1] + HALF) {
            for s in (mins[0] + HALF)..=(maxs[0] + HALF) {
                let (st, xyz) = self.make_sky_vec(
                    (s - HALF) as f32 / HALF as f32,
                    (t - HALF) as f32 / HALF as f32,
                    i,
                    z_far,
                );
                let (t, s) = (t as usize, s as usize);
                self.sky_tex_coords[t][s] = st;
                self.sky_points[t][s] = [xyz[0], xyz[1], xyz[2], 0.0];
            }
        }
        Some((mins, maxs))
    }

    /// `R_InitSkyTexCoords`: the cloud layer texture coordinates for
    /// `height_cloud` (`MakeSkyVec` with `zFar` 1024).
    pub fn init_sky_tex_coords(&mut self, height_cloud: f32) {
        let radius_world = 4096.0f32;
        let sqr = |a: f32| a * a;

        for i in 0..6 {
            for t in 0..=SKY_SUBDIVISIONS {
                for s in 0..=SKY_SUBDIVISIONS {
                    // compute vector from view origin to sky side integral point
                    let (_, sky_vec) = self.make_sky_vec(
                        (s as i32 - HALF) as f32 / HALF as f32,
                        (t as i32 - HALF) as f32 / HALF as f32,
                        i,
                        1024.0,
                    );

                    // compute parametric value 'p' that intersects with cloud layer
                    let inner = sqr(sky_vec[2]) * sqr(radius_world)
                        + 2.0 * sqr(sky_vec[0]) * radius_world * height_cloud
                        + sqr(sky_vec[0]) * sqr(height_cloud)
                        + 2.0 * sqr(sky_vec[1]) * radius_world * height_cloud
                        + sqr(sky_vec[1]) * sqr(height_cloud)
                        + 2.0 * sqr(sky_vec[2]) * radius_world * height_cloud
                        + sqr(sky_vec[2]) * sqr(height_cloud);
                    let p = ((1.0f32 / (2.0 * dot(&sky_vec, &sky_vec))) as f64
                        * ((-2.0 * sky_vec[2] * radius_world) as f64
                            + 2.0 * (inner as f64).sqrt())) as f32;

                    self.cloud_tex_p[i][t][s] = p;

                    // compute intersection point based on p
                    let mut v = Vec3::new(sky_vec[0], sky_vec[1], sky_vec[2]) * p;
                    v[2] += radius_world;

                    // compute vector from world origin to intersection point 'v'
                    v.normalize();

                    let s_rad = q_acos(v[0]);
                    let t_rad = q_acos(v[1]);

                    self.cloud_tex_coords[i][t][s] = [s_rad, t_rad];
                }
            }
        }
    }

    /// The vertex generation of `DrawSkyBox` and `DrawSkySide`, without
    /// GL: for each box side with something to draw, the outer box image
    /// it takes (an index into `skyParms.outerbox`, `sky_texorder`) and
    /// its rows of triangle strips (`GL_TRIANGLE_STRIP`), relative to the
    /// view origin, for a far plane at `z_far`. Uses the side bounds of
    /// [`SkyModState::clip_sky_polygons`].
    pub fn sky_box(&mut self, z_far: f32) -> Vec<SkyBoxSide> {
        self.sky_min = 0.0;
        self.sky_max = 1.0;

        self.sky_tex_coords = Default::default();

        let mut sides = Vec::new();
        for i in 0..6 {
            let Some((mins, maxs)) = self.sky_box_side(i, z_far) else {
                continue;
            };
            let mut strips = Vec::new();
            for t in (mins[1] + HALF)..(maxs[1] + HALF) {
                let t = t as usize;
                let mut strip = Vec::new();
                for s in (mins[0] + HALF)..=(maxs[0] + HALF) {
                    let s = s as usize;
                    for t in [t, t + 1] {
                        let p = self.sky_points[t][s];
                        let st = self.sky_tex_coords[t][s];
                        strip.push(SkyVertex { st, xyz: [p[0], p[1], p[2]] });
                    }
                }
                strips.push(strip);
            }
            sides.push(SkyBoxSide { image: SKY_TEXORDER[i], strips });
        }
        sides
    }
}

impl TrRenderer {
    /// `DrawSkySide`: the side's triangle strips with `image`.
    fn draw_sky_side(&mut self, image: Option<crate::ImageIndex>, strips: &[Vec<SkyVertex>]) {
        self.gl_bind_opt(image);
        let gl = self.gl();

        // SAFETY: current context; the pointers are to `strips`.
        unsafe {
            for strip in strips {
                gl.begin(qgl::GL_TRIANGLE_STRIP);
                for v in strip {
                    gl.tex_coord2fv(v.st.as_ptr());
                    gl.vertex3fv(v.xyz.as_ptr());
                }
                gl.end();
            }
        }
    }

    /// `DrawSkyBox`.
    fn draw_sky_box(&mut self, outerbox: [Option<crate::ImageIndex>; 6]) {
        let z_far = self.back_end.view_parms.z_far;
        for side in self.sky.sky_box(z_far) {
            self.draw_sky_side(outerbox[side.image], &side.strips);
        }
    }

    /// `FillCloudySkySide`. ERR_DROP past `SHADER_MAX_VERTEXES`.
    fn fill_cloudy_sky_side(&mut self, mins: [i32; 2], maxs: [i32; 2], add_indexes: bool) -> Q3Result<()> {
        let vertex_start = self.tess.num_vertexes as u32;
        let t_height = (maxs[1] - mins[1] + 1) as u32;
        let s_width = (maxs[0] - mins[0] + 1) as u32;
        let origin = self.back_end.view_parms.ori.origin;

        for t in (mins[1] + HALF)..=(maxs[1] + HALF) {
            for s in (mins[0] + HALF)..=(maxs[0] + HALF) {
                let (t, s) = (t as usize, s as usize);
                let n = self.tess.num_vertexes;
                let p = self.sky.sky_points[t][s];
                self.tess.xyz[n][0] = p[0] + origin[0];
                self.tess.xyz[n][1] = p[1] + origin[1];
                self.tess.xyz[n][2] = p[2] + origin[2];
                self.tess.tex_coords[n][0] = self.sky.sky_tex_coords[t][s];

                self.tess.num_vertexes += 1;

                if self.tess.num_vertexes >= SHADER_MAX_VERTEXES {
                    drop_error!("SHADER_MAX_VERTEXES hit in FillCloudySkySide()");
                }
            }
        }

        // only add indexes for one pass, otherwise it would draw multiple times for each pass
        if add_indexes {
            for t in 0..t_height.saturating_sub(1) {
                for s in 0..s_width.saturating_sub(1) {
                    let quad = [
                        vertex_start + s + t * s_width,
                        vertex_start + s + (t + 1) * s_width,
                        vertex_start + s + 1 + t * s_width,
                        vertex_start + s + (t + 1) * s_width,
                        vertex_start + s + 1 + (t + 1) * s_width,
                        vertex_start + s + 1 + t * s_width,
                    ];
                    let ni = self.tess.num_indexes;
                    if ni + 6 > crate::SHADER_MAX_INDEXES {
                        drop_error!("SHADER_MAX_INDEXES hit in FillCloudySkySide()");
                    }
                    self.tess.indexes[ni..ni + 6].copy_from_slice(&quad);
                    self.tess.num_indexes += 6;
                }
            }
        }
        Ok(())
    }

    /// `FillCloudBox`.
    fn fill_cloud_box(&mut self, stage: usize) -> Q3Result<()> {
        let z_far = self.back_end.view_parms.z_far;
        for i in 0..6 {
            // FIXME? shader->sky.fullClouds: always true in 1.32
            let min_t = -(HALF as f32);

            // still don't want to draw the bottom, even if fullClouds
            if i == 5 {
                continue;
            }

            let Some((mins, maxs)) = self.sky.side_subdivisions(i, min_t) else {
                continue;
            };

            //
            // iterate through the subdivisions
            //
            for t in (mins[1] + HALF)..=(maxs[1] + HALF) {
                for s in (mins[0] + HALF)..=(maxs[0] + HALF) {
                    let (_, xyz) = self.sky.make_sky_vec(
                        (s - HALF) as f32 / HALF as f32,
                        (t - HALF) as f32 / HALF as f32,
                        i,
                        z_far,
                    );
                    let (t, s) = (t as usize, s as usize);
                    self.sky.sky_points[t][s] = [xyz[0], xyz[1], xyz[2], 0.0];
                    self.sky.sky_tex_coords[t][s] = self.sky.cloud_tex_coords[i][t][s];
                }
            }

            // only add indexes for first stage
            self.fill_cloudy_sky_side(mins, maxs, stage == 0)?;
        }
        Ok(())
    }

    /// `R_BuildCloudData`: the cloud layers of `tess.shader` as the
    /// vertexes and indexes of `tess`, for the generic stage iterator.
    pub fn r_build_cloud_data(&mut self) -> Q3Result<()> {
        let shader: &Shader = &self.tr.shaders[self.tess.shader];
        let (cloud_height, num_stages) = (shader.sky.cloud_height, shader.stages.len());

        self.sky.sky_min = (1.0 / 256.0f32 as f64) as f32; // FIXME: not correct?
        self.sky.sky_max = (255.0 / 256.0f32 as f64) as f32;

        // set up for drawing
        self.tess.num_indexes = 0;
        self.tess.num_vertexes = 0;

        if cloud_height != 0.0 {
            for i in 0..num_stages {
                self.fill_cloud_box(i)?;
            }
        }
        Ok(())
    }

    /// `R_InitSkyTexCoords`: the cloud layer texture coordinates for
    /// `cloud_layer_height` (called by the shader parser for `skyParms`).
    pub fn r_init_sky_tex_coords(&mut self, cloud_layer_height: f32) {
        // init zfar so MakeSkyVec works even though
        // a world hasn't been bounded
        self.back_end.view_parms.z_far = 1024.0;

        self.sky.init_sky_tex_coords(cloud_layer_height);
    }

    /// `RB_DrawSun` (1.32: not called, `r_drawSun` checked).
    pub fn rb_draw_sun(&mut self) -> Q3Result<()> {
        if !self.back_end.sky_rendered_this_view {
            return Ok(());
        }
        if self.cvars.r_draw_sun.integer() == 0 {
            return Ok(());
        }
        let gl = self.gl();
        let vp = self.back_end.view_parms;
        // SAFETY: current context.
        unsafe {
            gl.load_matrixf(vp.world.model_matrix.as_ptr());
            gl.translatef(vp.ori.origin[0], vp.ori.origin[1], vp.ori.origin[2]);
        }

        let dist = (vp.z_far as f64 / 1.75) as f32; // div sqrt(3)
        let size = (dist as f64 * 0.4) as f32;

        let sun_dir = self.tr.sun_direction;
        let origin = sun_dir * dist;
        let mut vec1 = perpendicular_vector(sun_dir);
        let mut vec2 = sun_dir.cross(vec1);

        vec1 *= size;
        vec2 *= size;

        // farthest depth range
        // SAFETY: current context.
        unsafe { gl.depth_range(1.0, 1.0) };

        // FIXME: use quad stamp
        self.rb_begin_surface(self.tr.sun_shader, self.tess.fog_num);
        let corners = [
            (origin - vec1 - vec2, [0.0, 0.0]),
            (origin + vec1 - vec2, [0.0, 1.0]),
            (origin + vec1 + vec2, [1.0, 1.0]),
            (origin - vec1 + vec2, [1.0, 0.0]),
        ];
        for (p, st) in corners {
            let n = self.tess.num_vertexes;
            self.tess.xyz[n][..3].copy_from_slice(&p.0);
            self.tess.tex_coords[n][0] = st;
            self.tess.vertex_colors[n][..3].fill(255);
            self.tess.num_vertexes += 1;
        }
        let ni = self.tess.num_indexes;
        self.tess.indexes[ni..ni + 6].copy_from_slice(&[0, 1, 2, 0, 2, 3]);
        self.tess.num_indexes += 6;

        let r = self.rb_end_surface();

        // back to normal depth range
        // SAFETY: current context.
        unsafe { gl.depth_range(0.0, 1.0) };
        r
    }

    /// `RB_StageIteratorSky`: draws the outer box, the cloud layers
    /// (`R_BuildCloudData`) and the inner box of the sky surfaces in
    /// `tess`.
    ///
    /// ioq3 fix: the box is drawn with front-sided culling set through
    /// `GL_Cull` (C leaves whatever culling the previous shader set).
    pub fn rb_stage_iterator_sky(&mut self) -> Q3Result<()> {
        if self.cvars.r_fastsky.integer() != 0 {
            return Ok(());
        }
        let gl = self.gl();

        // go through all the polygons and project them onto
        // the sky box to see which blocks on each side need
        // to be drawn
        let ni = self.tess.num_indexes.min(crate::SHADER_MAX_INDEXES);
        let nv = self.tess.num_vertexes.min(SHADER_MAX_VERTEXES);
        let view_origin = self.back_end.view_parms.ori.origin;
        self.sky.clip_sky_polygons(&self.tess.xyz[..nv], &self.tess.indexes[..ni], view_origin)?;

        // r_showsky will let all the sky blocks be drawn in
        // front of everything to allow developers to see how
        // much sky is getting sucked in
        // SAFETY (all blocks): current context.
        unsafe {
            if self.cvars.r_showsky.integer() != 0 {
                gl.depth_range(0.0, 0.0);
            } else {
                gl.depth_range(1.0, 1.0);
            }
        }

        // draw the outer skybox
        let outerbox = self.tr.shaders[self.tess.shader].sky.outerbox;
        if let Some(o) = outerbox[0]
            && o != self.tr.default_image
        {
            let il = self.tr.identity_light;
            unsafe {
                gl.color3f(il, il, il);
                gl.push_matrix();
            }
            self.gl_state(0)?;
            self.gl_cull(CullType::FrontSided);
            unsafe { gl.translatef(view_origin[0], view_origin[1], view_origin[2]) };

            self.draw_sky_box(outerbox);

            unsafe { gl.pop_matrix() };
        }

        // generate the vertexes for all the clouds, which will be drawn
        // by the generic shader routine
        self.r_build_cloud_data()?;

        self.rb_stage_iterator_generic()?;

        // draw the inner skybox

        // back to normal depth range
        unsafe { gl.depth_range(0.0, 1.0) };

        // note that sky was drawn so we will draw a sun later
        self.back_end.sky_rendered_this_view = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds(s: &SkyModState, axis: usize) -> [f32; 4] {
        [s.sky_mins[0][axis], s.sky_mins[1][axis], s.sky_maxs[0][axis], s.sky_maxs[1][axis]]
    }

    #[test]
    fn polygon_on_one_side() {
        let mut s = SkyModState::default();
        s.clear_sky_box();
        // a small triangle straight ahead (+x): side 0, s = -y/x, t = z/x
        let tri = [[100.0, 10.0, 0.0], [100.0, -10.0, 0.0], [100.0, 0.0, 20.0]];
        s.clip_sky_polygon(&tri, 0).unwrap();
        assert_eq!(bounds(&s, 0), [-0.1, 0.0, 0.1, 0.2]);
        for axis in 1..6 {
            assert_eq!(bounds(&s, axis), [9999.0, 9999.0, -9999.0, -9999.0]);
        }

        // straight up: side 4
        s.clear_sky_box();
        let tri = [[10.0, 0.0, 100.0], [-10.0, 0.0, 100.0], [0.0, 10.0, 100.0]];
        s.clip_sky_polygon(&tri, 0).unwrap();
        assert_eq!(bounds(&s, 4), [-0.1, -0.1, 0.0, 0.1]);
    }

    #[test]
    fn polygon_split_between_sides() {
        let mut s = SkyModState::default();
        s.clear_sky_box();
        // spans the +x / +y edge: clipped by the x = y plane into the
        // +x side (0) and the +y side (2), meeting at the edge
        let tri = [[100.0, 0.0, -10.0], [0.0, 100.0, -10.0], [50.0, 50.0, 40.0]];
        s.clip_sky_polygon(&tri, 0).unwrap();
        let b0 = bounds(&s, 0);
        let b2 = bounds(&s, 2);
        // side 0: s = -y/x reaches -1 at the edge
        assert!((b0[0] + 1.0).abs() < 1e-5, "{b0:?}");
        assert!((b0[2] - 0.0).abs() < 1e-5, "{b0:?}");
        // side 2: s = x/y reaches 1 at the edge
        assert!((b2[2] - 1.0).abs() < 1e-5, "{b2:?}");
        assert!(b2[0].abs() < 1e-5, "{b2:?}");
        // t = z / dominant axis (the edge point at z = -10 gives -0.2)
        assert!((b0[1] + 0.2).abs() < 1e-5 && (b0[3] - 0.8).abs() < 1e-5, "{b0:?}");
        assert!((b2[1] + 0.2).abs() < 1e-5 && (b2[3] - 0.8).abs() < 1e-5, "{b2:?}");

        // the down side never got anything
        assert_eq!(bounds(&s, 5)[0], 9999.0);

        // the whole-triangle helper does the same from world space
        let mut s2 = SkyModState::default();
        let xyz: Vec<[f32; 4]> =
            tri.iter().map(|p| [p[0] + 1.0, p[1] + 2.0, p[2] + 3.0, 0.0]).collect();
        s2.clip_sky_polygons(&xyz, &[0, 1, 2], Vec3::new(1.0, 2.0, 3.0)).unwrap();
        assert_eq!(bounds(&s2, 0), b0);
        assert_eq!(bounds(&s2, 2), b2);
    }

    #[test]
    fn too_many_clip_verts() {
        let mut s = SkyModState::default();
        let poly = vec![[1.0f32, 0.0, 0.0]; MAX_CLIP_VERTS - 1];
        assert!(s.clip_sky_polygon(&poly, 0).is_err());
    }

    #[test]
    fn sky_vecs_and_box_side() {
        let mut s = SkyModState { sky_min: 0.0, sky_max: 1.0, ..Default::default() };
        // side 0 center looks down +x; s = -1 is +y (left)
        let (st, xyz) = s.make_sky_vec(0.0, 0.0, 0, 1750.0);
        assert_eq!(xyz, [1000.0, 0.0, 0.0]);
        assert_eq!(st, [0.5, 0.5]);
        let (st, xyz) = s.make_sky_vec(-1.0, 1.0, 0, 1750.0);
        assert_eq!(xyz, [1000.0, 1000.0, 1000.0]);
        assert_eq!(st, [0.0, 0.0]);
        // the clamp avoids the bilerp seam
        s.sky_min = 1.0 / 256.0;
        s.sky_max = 255.0 / 256.0;
        let (st, _) = s.make_sky_vec(-1.0, -1.0, 4, 1750.0);
        assert_eq!(st, [1.0 / 256.0, 1.0 - 1.0 / 256.0]);

        // a polygon covering a quarter of side 0 gives a 5x5 grid
        s.clear_sky_box();
        s.sky_mins[0][0] = -0.4;
        s.sky_mins[1][0] = -0.1;
        s.sky_maxs[0][0] = 0.2;
        s.sky_maxs[1][0] = 0.3;
        s.sky_min = 0.0;
        s.sky_max = 1.0;
        let (mins, maxs) = s.sky_box_side(0, 1750.0).unwrap();
        assert_eq!((mins, maxs), ([-2, -1], [1, 2]));
        assert_eq!(s.sky_points[4][4], [1000.0, 0.0, 0.0, 0.0]);
        assert_eq!(s.sky_points[6][2], [1000.0, 500.0, 500.0, 0.0]);
        // empty sides are skipped
        assert!(s.sky_box_side(1, 1750.0).is_none());
    }

    #[test]
    fn sky_box_strips() {
        let mut s = SkyModState::default();
        s.clear_sky_box();
        // the same quarter of side 0 as above, plus nothing elsewhere
        s.sky_mins[0][0] = -0.4;
        s.sky_mins[1][0] = -0.1;
        s.sky_maxs[0][0] = 0.2;
        s.sky_maxs[1][0] = 0.3;
        let sides = s.sky_box(1750.0);
        assert_eq!(sides.len(), 1);
        assert_eq!(sides[0].image, SKY_TEXORDER[0]);
        // t from -1 to 2: three strips over s from -2 to 1, two vertexes each
        assert_eq!(sides[0].strips.len(), 3);
        assert!(sides[0].strips.iter().all(|strip| strip.len() == 8));
        // the strip alternates rows t and t + 1 (grid t = 3, 4; s = 2)
        let v = sides[0].strips[0][0];
        assert_eq!(v.xyz, [1000.0, 500.0, -250.0]);
        assert_eq!(v.st, [0.25, 0.625]);
        assert_eq!(sides[0].strips[0][1].xyz, [1000.0, 500.0, 0.0]);
        assert_eq!(sides[0].strips[2][7].xyz, [1000.0, -250.0, 500.0]);
    }

    #[test]
    fn cloud_tex_coords() {
        let mut s = SkyModState { sky_min: 0.0, sky_max: 1.0, ..Default::default() };
        s.init_sky_tex_coords(512.0);
        // straight up (center of the top side): the cloud layer is hit at
        // p = height / box size, at the zenith (acos 0 = pi/2 for s and t)
        let c = s.cloud_tex_coords[4][4][4];
        assert!((c[0] - std::f32::consts::FRAC_PI_2).abs() < 1e-5, "{c:?}");
        assert!((c[1] - std::f32::consts::FRAC_PI_2).abs() < 1e-5, "{c:?}");
        let box_size = (1024.0f64 / 1.75) as f32;
        assert!((s.cloud_tex_p[4][4][4] - 512.0 / box_size).abs() < 1e-4);
        // towards the horizon the layer is farther away
        assert!(s.cloud_tex_p[0][4][4] > s.cloud_tex_p[4][4][4]);
    }
}
