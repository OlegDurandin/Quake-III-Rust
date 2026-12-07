//! The front end's view setup: culling, entity orientation, portals and
//! mirrors, draw surface generation and sorting. Port of `tr_main.c`.
//! Group C.

use std::f64::consts::PI;

use q3_client::refapi::{
    Orientation, RDF_NOWORLDMODEL, RF_FIRST_PERSON, RF_THIRD_PERSON, RT_BEAM, RT_LIGHTNING,
    RT_MODEL, RT_PORTALSURFACE, RT_RAIL_CORE, RT_RAIL_RINGS, RT_SPRITE,
};
use q3_common::common::Common;
use q3_common::drop_error;
use q3_common::error::Q3Result;
use q3_shared::ENTITYNUM_WORLD;
use q3_shared::com_dprintf;
use q3_shared::math::{
    PLANE_NON_AXIAL, Plane, Vec3, perpendicular_vector, plane_from_points,
    rotate_point_around_vector,
};

use crate::native_math::{render_dot, render_mul_add};
use crate::{
    CULL_CLIP, CULL_IN, CULL_OUT, CullType, DRAWSURF_MASK, DrawSurf, EntityRef, MAX_DRAWSURFS,
    MAX_SHADERS, ModelData, OrientationR, QSORT_ENTITYNUM_SHIFT, QSORT_FOGNUM_SHIFT,
    QSORT_SHADERNUM_SHIFT, ShaderIndex, SurfaceData, SurfaceRef, TrRefEntity, TrRenderer,
    ViewParms, sort,
};

/// `s_flipMatrix`: converts from our coordinate system (looking down X) to
/// OpenGL's (looking down -Z).
const S_FLIP_MATRIX: [f32; 16] = [
    0.0, 0.0, -1.0, 0.0, //
    -1.0, 0.0, 0.0, 0.0, //
    0.0, 1.0, 0.0, 0.0, //
    0.0, 0.0, 0.0, 1.0,
];

/// `myGlMultMatrix`: `out = a * b` (row-major as GL stores them).
pub fn my_gl_mult_matrix(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    let mut out = [0.0f32; 16];
    for i in 0..4 {
        for j in 0..4 {
            let xy = render_mul_add(a[i * 4], b[j], a[i * 4 + 1] * b[4 + j]);
            let xyz = render_mul_add(a[i * 4 + 2], b[8 + j], xy);
            out[i * 4 + j] = render_mul_add(a[i * 4 + 3], b[12 + j], xyz);
        }
    }
    out
}

/// `R_RotateForEntity`: the orientation (and model matrix) of `ent` as
/// seen from `view_parms`.
pub fn r_rotate_for_entity(ent: &TrRefEntity, view_parms: &ViewParms) -> OrientationR {
    if ent.e.re_type != RT_MODEL {
        return view_parms.world;
    }

    let mut or = OrientationR {
        origin: ent.e.origin,
        axis: ent.e.axis,
        ..OrientationR::default()
    };

    let mut gl_matrix = [0.0f32; 16];
    for c in 0..3 {
        gl_matrix[c] = or.axis[0][c];
        gl_matrix[4 + c] = or.axis[1][c];
        gl_matrix[8 + c] = or.axis[2][c];
        gl_matrix[12 + c] = or.origin[c];
    }
    gl_matrix[15] = 1.0;

    or.model_matrix = my_gl_mult_matrix(&gl_matrix, &view_parms.world.model_matrix);

    // the viewer origin in the model's space (fog, specular, environment
    // mapping)
    let delta = view_parms.ori.origin - or.origin;

    // compensate for scale in the axes if necessary
    let axis_length = if ent.e.non_normalized_axes != 0 {
        let l = ent.e.axis[0].length();
        if l == 0.0 { 0.0 } else { 1.0 / l }
    } else {
        1.0
    };

    for i in 0..3 {
        or.view_origin[i] = render_dot(delta, or.axis[i]) * axis_length;
    }
    or
}

/// `R_TransformModelToClip`: `(eye, clip)` coordinates of `src`.
pub fn r_transform_model_to_clip(
    src: Vec3,
    model_matrix: &[f32; 16],
    projection_matrix: &[f32; 16],
) -> ([f32; 4], [f32; 4]) {
    let mut eye = [0.0f32; 4];
    let mut dst = [0.0f32; 4];
    for i in 0..4 {
        eye[i] = src[0] * model_matrix[i]
            + src[1] * model_matrix[i + 4]
            + src[2] * model_matrix[i + 8]
            + model_matrix[i + 12];
    }
    for i in 0..4 {
        dst[i] = eye[0] * projection_matrix[i]
            + eye[1] * projection_matrix[i + 4]
            + eye[2] * projection_matrix[i + 8]
            + eye[3] * projection_matrix[i + 12];
    }
    (eye, dst)
}

/// `R_TransformClipToWindow`: `(normalized, window)` coordinates of a clip
/// space point in `view`.
pub fn r_transform_clip_to_window(clip: &[f32; 4], view: &ViewParms) -> ([f32; 4], [f32; 4]) {
    let mut normalized = [0.0f32; 4];
    let mut window = [0.0f32; 4];
    normalized[0] = clip[0] / clip[3];
    normalized[1] = clip[1] / clip[3];
    normalized[2] = (clip[2] + clip[3]) / (2.0 * clip[3]);

    window[0] = 0.5 * (1.0 + normalized[0]) * view.viewport_width as f32;
    window[1] = 0.5 * (1.0 + normalized[1]) * view.viewport_height as f32;
    window[2] = normalized[2];

    // C: (int)(window + 0.5), with 0.5 a double
    window[0] = (window[0] as f64 + 0.5) as i32 as f32;
    window[1] = (window[1] as f64 + 0.5) as i32 as f32;
    (normalized, window)
}

/// `R_MirrorPoint`.
fn r_mirror_point(v: Vec3, surface: &Orientation, camera: &Orientation) -> Vec3 {
    let local = v - surface.origin;
    let mut transformed = Vec3::ZERO;
    for i in 0..3 {
        let d = local.dot(surface.axis[i]);
        transformed = transformed.ma(d, camera.axis[i]);
    }
    transformed + camera.origin
}

/// `R_MirrorVector`.
fn r_mirror_vector(v: Vec3, surface: &Orientation, camera: &Orientation) -> Vec3 {
    let mut out = Vec3::ZERO;
    for i in 0..3 {
        let d = v.dot(surface.axis[i]);
        out = out.ma(d, camera.axis[i]);
    }
    out
}

/// A plane from `PlaneFromPoints` (C leaves a degenerate plane's normal
/// zeroed; its uninitialized distance becomes 0 here).
fn plane_through(a: Vec3, b: Vec3, c: Vec3) -> Plane {
    let p = plane_from_points(a, b, c).unwrap_or([0.0; 4]);
    Plane {
        normal: Vec3::new(p[0], p[1], p[2]),
        dist: p[3],
        ..Plane::default()
    }
}

/// The `{1, 0, 0}` plane C uses for surfaces without one.
fn default_plane() -> Plane {
    Plane {
        normal: Vec3::new(1.0, 0.0, 0.0),
        ..Plane::default()
    }
}

/// The `qsortFast` cutoff between quicksort and the selection sort.
const CUTOFF: usize = 8;

/// `shortsort` of qsortFast: sorts `a[lo..=hi]` by repeatedly swapping the
/// (last found) maximum to the end.
fn shortsort(a: &mut [DrawSurf], lo: usize, mut hi: usize) {
    while hi > lo {
        let mut max = lo;
        for p in lo + 1..=hi {
            if a[p].sort > a[max].sort {
                max = p;
            }
        }
        a.swap(max, hi);
        hi -= 1;
    }
}

/// `qsortFast`: the (unstable) quicksort of `tr_main.c`, ported step by
/// step so that draw surfaces with equal sort keys end up in the same
/// order as with the C renderer.
pub fn qsort_fast(a: &mut [DrawSurf]) {
    let num = a.len();
    if num < 2 {
        return;
    }
    // no more than 1 + log2(num) entries are needed
    let mut lostk = [0usize; 30];
    let mut histk = [0usize; 30];
    let mut stkptr: usize = 0;

    let mut lo = 0usize;
    let mut hi = num - 1;

    loop {
        // recurse:
        let size = hi - lo + 1;
        let mut pending_recurse = false;

        if size <= CUTOFF {
            shortsort(a, lo, hi);
        } else {
            // the middle element is the partition element
            let mid = lo + size / 2;
            a.swap(mid, lo);

            // loguy and higuy are signed-like: higuy starts at hi + 1
            let mut loguy = lo;
            let mut higuy = hi + 1;

            loop {
                loop {
                    loguy += 1;
                    if !(loguy <= hi && a[loguy].sort <= a[lo].sort) {
                        break;
                    }
                }
                loop {
                    higuy -= 1;
                    if !(higuy > lo && a[higuy].sort >= a[lo].sort) {
                        break;
                    }
                }
                if higuy < loguy {
                    break;
                }
                a.swap(loguy, higuy);
            }

            // put the partition element in place
            a.swap(lo, higuy);

            // sort [lo, higuy - 1] and [loguy, hi], the smaller one first.
            // C: higuy - 1 - lo >= hi - loguy, in element units (higuy >= lo,
            // so higuy - 1 - lo >= -1)
            if higuy as isize - 1 - lo as isize >= hi as isize - loguy as isize {
                if lo + 1 < higuy {
                    lostk[stkptr] = lo;
                    histk[stkptr] = higuy - 1;
                    stkptr += 1;
                }
                if loguy < hi {
                    lo = loguy;
                    pending_recurse = true;
                }
            } else {
                if loguy < hi {
                    lostk[stkptr] = loguy;
                    histk[stkptr] = hi;
                    stkptr += 1;
                }
                if lo + 1 < higuy {
                    hi = higuy - 1;
                    pending_recurse = true;
                }
            }
        }

        if pending_recurse {
            continue;
        }

        // pop a pending subarray from the stack
        if stkptr == 0 {
            return;
        }
        stkptr -= 1;
        lo = lostk[stkptr];
        hi = histk[stkptr];
    }
}

/// `RT_MAX_REF_ENTITY_TYPE`.
pub const RT_MAX_REF_ENTITY_TYPE: i32 = RT_PORTALSURFACE + 1;

impl TrRenderer {
    /// `R_AddDrawSurf`: appends a draw surface for the current entity
    /// (`tr.shifted_entity_num`) to `back_end_data.draw_surfs` (wrapping
    /// with `DRAWSURF_MASK`, as C does).
    pub fn r_add_draw_surf(
        &mut self,
        surface: SurfaceRef,
        shader: ShaderIndex,
        fog_index: i32,
        dlight_map: i32,
    ) {
        // instead of checking for overflow, the index wraps around
        let index = self.tr.refdef.num_draw_surfs & DRAWSURF_MASK;
        let sorted_index = self.tr.shaders[shader].sorted_index as u32;
        // the sort data is packed into a single 32 bit value so it can be
        // compared quickly during the sort
        let sort = (sorted_index << QSORT_SHADERNUM_SHIFT)
            | self.tr.shifted_entity_num
            | ((fog_index as u32) << QSORT_FOGNUM_SHIFT)
            | dlight_map as u32;
        self.back_end_data.draw_surfs[index] = DrawSurf { sort, surface };
        self.tr.refdef.num_draw_surfs += 1;
    }

    /// `R_DecomposeSort`: `(entity_num, shader, fog_num, dlight_map)` of a
    /// sort key; `shader` is a `tr.shaders` index (via `sorted_shaders`).
    pub fn r_decompose_sort(&self, sort: u32) -> (i32, ShaderIndex, i32, i32) {
        let fog_num = ((sort >> QSORT_FOGNUM_SHIFT) & 31) as i32;
        let sorted = ((sort >> QSORT_SHADERNUM_SHIFT) as usize) & (MAX_SHADERS - 1);
        // a sorted index past the registered shaders can only come from a
        // corrupt key; C reads a stale pointer, use the default shader
        let shader = self
            .tr
            .sorted_shaders
            .get(sorted)
            .copied()
            .unwrap_or(self.tr.default_shader);
        let entity_num = ((sort >> QSORT_ENTITYNUM_SHIFT) & 1023) as i32;
        let dlight_map = (sort & 3) as i32;
        (entity_num, shader, fog_num, dlight_map)
    }

    /// `R_CullLocalBox`: `CULL_IN` / `CULL_CLIP` / `CULL_OUT` of a box in
    /// the current entity's (`tr.ori`) space.
    pub fn r_cull_local_box(&self, bounds: &[Vec3; 2]) -> i32 {
        if self.cvars.r_nocull.integer() != 0 {
            return CULL_CLIP;
        }
        cull_local_box(&self.tr.ori, &self.tr.view_parms.frustum, bounds)
    }

    /// `R_CullPointAndRadius`: a world space sphere against the frustum.
    pub fn r_cull_point_and_radius(&self, origin: Vec3, radius: f32) -> i32 {
        if self.cvars.r_nocull.integer() != 0 {
            return CULL_CLIP;
        }
        cull_point_and_radius(&self.tr.view_parms.frustum, origin, radius)
    }

    /// `R_CullLocalPointAndRadius`: a sphere in the current entity's space.
    pub fn r_cull_local_point_and_radius(&self, origin: Vec3, radius: f32) -> i32 {
        let transformed = self.r_local_point_to_world(origin);
        self.r_cull_point_and_radius(transformed, radius)
    }

    /// `R_LocalNormalToWorld` (with `tr.ori`).
    pub fn r_local_normal_to_world(&self, local: Vec3) -> Vec3 {
        local_normal_to_world(&self.tr.ori, local)
    }

    /// `R_LocalPointToWorld` (with `tr.ori`).
    pub fn r_local_point_to_world(&self, local: Vec3) -> Vec3 {
        local_normal_to_world(&self.tr.ori, local) + self.tr.ori.origin
    }

    /// `R_WorldToLocal` (with `tr.ori`).
    pub fn r_world_to_local(&self, world: Vec3) -> Vec3 {
        let a = &self.tr.ori.axis;
        Vec3::new(world.dot(a[0]), world.dot(a[1]), world.dot(a[2]))
    }

    /// `R_RotateForViewer`: sets up `tr.ori` and the modelview matrix
    /// (`tr.view_parms.world`) for the current view.
    pub fn r_rotate_for_viewer(&mut self) {
        let vp = &self.tr.view_parms;
        let mut or = OrientationR::default();
        or.axis[0][0] = 1.0;
        or.axis[1][1] = 1.0;
        or.axis[2][2] = 1.0;
        or.view_origin = vp.ori.origin;

        // transform by the camera placement
        let origin = vp.ori.origin;
        let mut m = [0.0f32; 16];
        for r in 0..3 {
            m[r] = vp.ori.axis[r][0];
            m[4 + r] = vp.ori.axis[r][1];
            m[8 + r] = vp.ori.axis[r][2];
            m[12 + r] = render_dot(-origin, vp.ori.axis[r]);
        }
        m[15] = 1.0;

        // convert from our coordinate system (looking down X) to OpenGL's
        // coordinate system (looking down -Z)
        or.model_matrix = my_gl_mult_matrix(&m, &S_FLIP_MATRIX);

        self.tr.ori = or;
        self.tr.view_parms.world = or;
    }

    /// `SetFarClip`: the far plane distance from the visible bounds.
    fn set_far_clip(&mut self) {
        // not rendering the world (icons, menus, etc): a 2k far clip plane
        if self.tr.refdef.rdflags & RDF_NOWORLDMODEL != 0 {
            self.tr.view_parms.z_far = 2048.0;
            return;
        }
        let vp = &self.tr.view_parms;
        let mut farthest = 0.0f32;
        for i in 0..8 {
            let v = Vec3::new(
                if i & 1 != 0 {
                    vp.vis_bounds[0][0]
                } else {
                    vp.vis_bounds[1][0]
                },
                if i & 2 != 0 {
                    vp.vis_bounds[0][1]
                } else {
                    vp.vis_bounds[1][1]
                },
                if i & 4 != 0 {
                    vp.vis_bounds[0][2]
                } else {
                    vp.vis_bounds[1][2]
                },
            );
            let to = v - vp.ori.origin;
            let distance = to[0] * to[0] + to[1] * to[1] + to[2] * to[2];
            if distance > farthest {
                farthest = distance;
            }
        }
        self.tr.view_parms.z_far = (farthest as f64).sqrt() as f32;
    }

    /// `R_SetupProjection`: computes the far clip and the projection
    /// matrix of `tr.view_parms`.
    pub fn r_setup_projection(&mut self) {
        // dynamically compute the far clip plane distance
        self.set_far_clip();
        self.tr.view_parms.projection_matrix = setup_projection_matrix(
            self.cvars.r_znear.value(),
            self.tr.view_parms.z_far,
            self.tr.refdef.fov_x,
            self.tr.refdef.fov_y,
        );
    }

    /// `R_SetupFrustum`: the culling planes of the current view.
    pub fn r_setup_frustum(&mut self) {
        let vp = &mut self.tr.view_parms;
        vp.frustum = setup_frustum(&vp.ori, vp.fov_x, vp.fov_y);
    }

    /// `R_PlaneForSurface`.
    fn r_plane_for_surface(&self, surface: SurfaceRef) -> Plane {
        match surface {
            SurfaceRef::World(i) => {
                let Some(world) = self.tr.world.as_deref() else {
                    return default_plane();
                };
                match world.surfaces.get(i as usize).map(|s| &s.data) {
                    Some(SurfaceData::Face(f)) => f.plane,
                    Some(SurfaceData::Triangles(tri)) => {
                        let vert = |n: usize| {
                            tri.indexes
                                .get(n)
                                .and_then(|&k| tri.verts.get(k as usize))
                                .map_or(Vec3::ZERO, |v| v.xyz)
                        };
                        plane_through(vert(0), vert(1), vert(2))
                    }
                    _ => default_plane(),
                }
            }
            SurfaceRef::Poly(i) => {
                let poly = self.back_end_data.polys[i as usize];
                let vert = |n: usize| {
                    if n < poly.num_verts {
                        self.back_end_data.poly_verts[poly.first_vert + n].xyz
                    } else {
                        Vec3::ZERO
                    }
                };
                plane_through(vert(0), vert(1), vert(2))
            }
            _ => default_plane(),
        }
    }

    /// The shared start of `R_GetPortalOrientations` and `IsMirror`:
    /// `(originalPlane, plane)`, the surface plane before and after the
    /// entity's rotation. Sets `tr.current_entity*` and `tr.ori` for
    /// non-world entities, as C does.
    fn portal_planes(&mut self, draw_surf: &DrawSurf, entity_num: i32) -> (Plane, Plane) {
        let mut original_plane = self.r_plane_for_surface(draw_surf.surface);
        let mut plane = original_plane;

        // rotate the plane if necessary
        if entity_num != ENTITYNUM_WORLD {
            self.tr.current_entity_num = entity_num;
            let ent = EntityRef::Scene(self.tr.refdef.first_entity + entity_num as usize);
            self.tr.current_entity = ent;

            // get the orientation of the entity
            self.tr.ori = r_rotate_for_entity(self.entity(ent), &self.tr.view_parms);

            // rotate the plane, but keep the non-rotated version for
            // matching against the portalSurface entities
            plane.normal = self.r_local_normal_to_world(original_plane.normal);
            plane.dist = original_plane.dist + plane.normal.dot(self.tr.ori.origin);

            // translate the original plane
            original_plane.dist += original_plane.normal.dot(self.tr.ori.origin);
        }
        (original_plane, plane)
    }

    /// `R_GetPortalOrientations`: `(surface, camera, pvsOrigin, mirror)` of
    /// the portal surface `draw_surf` of entity `entity_num`; `None` if
    /// there is no portal entity near its plane.
    fn r_get_portal_orientations(
        &mut self,
        draw_surf: &DrawSurf,
        entity_num: i32,
    ) -> Option<(Orientation, Orientation, Vec3, bool)> {
        let (original_plane, plane) = self.portal_planes(draw_surf, entity_num);

        let mut surface = Orientation::default();
        surface.axis[0] = plane.normal;
        surface.axis[1] = perpendicular_vector(surface.axis[0]);
        surface.axis[2] = surface.axis[0].cross(surface.axis[1]);

        // locate the portal entity closest to this plane: origin is the
        // portal's origin, oldorigin the camera's
        for i in 0..self.tr.refdef.num_entities {
            let e = self.back_end_data.entities[self.tr.refdef.first_entity + i].e;
            if e.re_type != RT_PORTALSURFACE {
                continue;
            }

            let d = e.origin.dot(original_plane.normal) - original_plane.dist;
            if !(-64.0..=64.0).contains(&d) {
                continue;
            }

            // the pvsOrigin comes from the entity
            let pvs_origin = e.oldorigin;

            // if the entity is just a mirror, don't use it as a camera point
            if e.oldorigin == e.origin {
                surface.origin = plane.normal * plane.dist;
                let camera = Orientation {
                    origin: surface.origin,
                    axis: [-surface.axis[0], surface.axis[1], surface.axis[2]],
                };
                return Some((surface, camera, pvs_origin, true));
            }

            // project the origin onto the surface plane to get an origin
            // point to rotate around
            let d = e.origin.dot(plane.normal) - plane.dist;
            surface.origin = e.origin.ma(-d, surface.axis[0]);

            // now get the camera origin and orientation
            let mut camera = Orientation {
                origin: e.oldorigin,
                axis: e.axis,
            };
            camera.axis[0] = -camera.axis[0];
            camera.axis[1] = -camera.axis[1];

            // optionally rotate
            let rotate = if e.oldframe != 0 {
                if e.frame != 0 {
                    // continuous rotate, `frame` is the speed
                    Some((self.tr.refdef.time as f32 / 1000.0) * e.frame as f32)
                } else {
                    // bobbing rotate, with skinNum being the rotation offset
                    let d = ((self.tr.refdef.time as f32 * 0.003) as f64).sin() as f32;
                    Some(e.skin_num as f32 + d * 4.0)
                }
            } else if e.skin_num != 0 {
                Some(e.skin_num as f32)
            } else {
                None
            };
            if let Some(d) = rotate {
                let transformed = camera.axis[1];
                camera.axis[1] = rotate_point_around_vector(camera.axis[0], transformed, d);
                camera.axis[2] = camera.axis[0].cross(camera.axis[1]);
            }
            return Some((surface, camera, pvs_origin, false));
        }

        // no portal entity: don't render anything. It can't be treated as
        // a mirror, since without a portal entity the server won't have
        // sent the right entities; with local prediction this happens
        // easily, so no message is printed.
        None
    }

    /// `IsMirror`.
    fn is_mirror(&mut self, draw_surf: &DrawSurf, entity_num: i32) -> bool {
        let (original_plane, _plane) = self.portal_planes(draw_surf, entity_num);

        for i in 0..self.tr.refdef.num_entities {
            let e = &self.back_end_data.entities[self.tr.refdef.first_entity + i].e;
            if e.re_type != RT_PORTALSURFACE {
                continue;
            }
            let d = e.origin.dot(original_plane.normal) - original_plane.dist;
            if !(-64.0..=64.0).contains(&d) {
                continue;
            }
            // a mirror if the camera point is the portal itself
            return e.oldorigin == e.origin;
        }
        false
    }

    /// `SurfIsOffscreen`: whether a portal surface is completely off
    /// screen, backfaced or beyond its shader's portal range. Tessellates
    /// the surface into `tess` (with `RB_BeginSurface` / `rb_surface`).
    fn surf_is_offscreen(&mut self, draw_surf: &DrawSurf) -> Q3Result<bool> {
        self.r_rotate_for_viewer();

        let (entity_num, shader, fog_num, _dlighted) = self.r_decompose_sort(draw_surf.sort);
        self.rb_begin_surface(shader, fog_num);
        self.rb_surface(draw_surf.surface)?;

        let mut point_and: u32 = !0;
        for i in 0..self.tess.num_vertexes {
            let xyz = self.tess.xyz[i];
            let (_eye, clip) = r_transform_model_to_clip(
                Vec3::new(xyz[0], xyz[1], xyz[2]),
                &self.tr.ori.model_matrix,
                &self.tr.view_parms.projection_matrix,
            );
            let mut point_flags = 0u32;
            for j in 0..3 {
                if clip[j] >= clip[3] {
                    point_flags |= 1 << (j * 2);
                } else if clip[j] <= -clip[3] {
                    point_flags |= 1 << (j * 2 + 1);
                }
            }
            point_and &= point_flags;
        }

        // trivially reject
        if point_and != 0 {
            return Ok(true);
        }

        // determine if this surface is backfaced and also the distance to
        // the nearest vertex so it can be culled by portal range (good
        // enough for the portals in the game)
        let mut shortest = 100_000_000.0f32;
        let mut num_triangles = self.tess.num_indexes / 3;
        for i in (0..self.tess.num_indexes).step_by(3) {
            let idx = self.tess.indexes[i] as usize;
            let p = self.tess.xyz[idx];
            let n = self.tess.normal[idx];
            let normal = Vec3::new(p[0], p[1], p[2]) - self.tr.view_parms.ori.origin;
            let len = normal.length_squared(); // lose the sqrt
            if len < shortest {
                shortest = len;
            }
            if normal.dot(Vec3::new(n[0], n[1], n[2])) >= 0.0 {
                num_triangles -= 1;
            }
        }
        if num_triangles == 0 {
            return Ok(true);
        }

        // mirrors can early out at this point, since they don't fade over
        // distance
        if self.is_mirror(draw_surf, entity_num) {
            return Ok(false);
        }

        let range = self.tr.shaders[self.tess.shader].portal_range;
        Ok(shortest > range * range)
    }

    /// `R_MirrorViewBySurface`: renders the view through a portal or mirror
    /// surface. True if another view has been rendered.
    fn r_mirror_view_by_surface(
        &mut self,
        com: &mut Common,
        draw_surf: &DrawSurf,
        entity_num: i32,
    ) -> Q3Result<bool> {
        // don't recursively mirror
        if self.tr.view_parms.is_portal {
            com_dprintf!("WARNING: recursive mirror/portal found\n");
            return Ok(false);
        }

        if self.cvars.r_noportals.integer() != 0 || self.cvars.r_fastsky.integer() == 1 {
            return Ok(false);
        }

        // trivially reject portal/mirror
        if self.surf_is_offscreen(draw_surf)? {
            return Ok(false);
        }

        // save the old view parms to return to after the mirror view
        let old_parms = self.tr.view_parms;

        let mut new_parms = self.tr.view_parms;
        new_parms.is_portal = true;
        let Some((surface, camera, pvs_origin, mirror)) =
            self.r_get_portal_orientations(draw_surf, entity_num)
        else {
            return Ok(false); // bad portal, no portal entity
        };
        new_parms.pvs_origin = pvs_origin;
        new_parms.is_mirror = mirror;

        new_parms.ori.origin = r_mirror_point(old_parms.ori.origin, &surface, &camera);

        new_parms.portal_plane.normal = -camera.axis[0];
        new_parms.portal_plane.dist = camera.origin.dot(new_parms.portal_plane.normal);

        for i in 0..3 {
            new_parms.ori.axis[i] = r_mirror_vector(old_parms.ori.axis[i], &surface, &camera);
        }

        // OPTIMIZE: restrict the viewport on the mirrored view

        // render the mirror view
        self.r_render_view(com, &new_parms)?;

        self.tr.view_parms = old_parms;
        Ok(true)
    }

    /// `R_SpriteFogNum`: the fog volume a sprite is in (0 = none).
    pub fn r_sprite_fog_num(&self, ent: &TrRefEntity) -> i32 {
        if self.tr.refdef.rdflags & RDF_NOWORLDMODEL != 0 {
            return 0;
        }
        let Some(world) = self.tr.world.as_deref() else {
            return 0;
        };
        for (i, fog) in world.fogs.iter().enumerate().skip(1) {
            let inside = (0..3).all(|j| {
                ent.e.origin[j] - ent.e.radius < fog.bounds[1][j]
                    && ent.e.origin[j] + ent.e.radius > fog.bounds[0][j]
            });
            if inside {
                return i as i32;
            }
        }
        0
    }

    /// `R_SortDrawSurfs`: sorts `draw_surfs[first..][..num]`, renders a
    /// portal view first if one is visible, and queues the draw surfaces
    /// command.
    fn r_sort_draw_surfs(&mut self, com: &mut Common, first: usize, num: usize) -> Q3Result<()> {
        // it is possible for some views to not have any surfaces
        if num < 1 {
            // still needed for hyperspace cases
            self.r_add_draw_surf_cmd(first, num);
            return Ok(());
        }

        // sort the draw surfaces by sort type, then orientation, then shader
        qsort_fast(&mut self.back_end_data.draw_surfs[first..first + num]);

        // check for any pass through drawing, which may cause another view
        // to be rendered first
        for i in 0..num {
            let ds = self.back_end_data.draw_surfs[first + i];
            let (entity_num, shader, _fog_num, _dlighted) = self.r_decompose_sort(ds.sort);

            let sh = &self.tr.shaders[shader];
            if sh.sort > sort::SS_PORTAL {
                break;
            }

            // no shader should ever have this sort type
            if sh.sort == sort::SS_BAD {
                drop_error!("Shader '{}'with sort == SS_BAD", sh.name);
            }

            // if the mirror was completely clipped away, another surface may
            // need checking
            if self.r_mirror_view_by_surface(com, &ds, entity_num)? {
                // a debug option to see exactly what is being mirrored
                if self.cvars.r_portal_only.integer() != 0 {
                    return Ok(());
                }
                break; // only one mirror view at a time
            }
        }

        self.r_add_draw_surf_cmd(first, num);
        Ok(())
    }

    /// `R_AddEntitySurfaces`.
    fn r_add_entity_surfaces(&mut self) -> Q3Result<()> {
        if self.cvars.r_drawentities.integer() == 0 {
            return Ok(());
        }

        let first_entity = self.tr.refdef.first_entity;
        for num in 0..self.tr.refdef.num_entities {
            let index = first_entity + num;
            self.tr.current_entity_num = num as i32;
            self.tr.current_entity = EntityRef::Scene(index);

            self.back_end_data.entities[index].need_dlights = false;

            // preshift the value ORed into the draw surface sort
            self.tr.shifted_entity_num = (num as u32) << QSORT_ENTITYNUM_SHIFT;

            let e = self.back_end_data.entities[index].e;

            // the weapon model must be handled specially: the hacked weapon
            // position shouldn't show in mirrors, the true body position is
            // already drawn
            if e.renderfx & RF_FIRST_PERSON != 0 && self.tr.view_parms.is_portal {
                continue;
            }

            // simple generated models, like sprites and beams, are not culled
            match e.re_type {
                RT_PORTALSURFACE => {} // don't draw anything
                RT_SPRITE | RT_BEAM | RT_LIGHTNING | RT_RAIL_CORE | RT_RAIL_RINGS => {
                    // self blood sprites, talk balloons, etc. should not be
                    // drawn in the primary view (md3 entities may still want
                    // to cast shadows, so this isn't done for all entities)
                    if e.renderfx & RF_THIRD_PERSON != 0 && !self.tr.view_parms.is_portal {
                        continue;
                    }
                    let shader = self.r_get_shader_by_handle(e.custom_shader);
                    let fog = self.r_sprite_fog_num(&self.back_end_data.entities[index]);
                    self.r_add_draw_surf(SurfaceRef::Entity, shader, fog, 0);
                }
                RT_MODEL => {
                    // parts of tr.ori are needed for model culling
                    self.tr.ori = r_rotate_for_entity(
                        &self.back_end_data.entities[index],
                        &self.tr.view_parms,
                    );

                    let model = self.r_get_model_by_handle(e.h_model);
                    let model_index = model.index;
                    let kind = match &model.data {
                        ModelData::Mesh(_) => 1,
                        ModelData::Md4(_) => 2,
                        ModelData::Brush(_) => 3,
                        ModelData::Bad => 0,
                    };
                    self.tr.current_model = Some(model_index);
                    match kind {
                        1 => self.r_add_md3_surfaces(index),
                        2 => self.r_add_anim_surfaces(index),
                        3 => self.r_add_brush_model_surfaces(index),
                        _ => {
                            // null model axis
                            if e.renderfx & RF_THIRD_PERSON != 0 && !self.tr.view_parms.is_portal {
                                continue;
                            }
                            self.r_add_draw_surf(SurfaceRef::Entity, self.tr.default_shader, 0, 0);
                        }
                    }
                }
                _ => drop_error!("R_AddEntitySurfaces: Bad reType"),
            }
        }
        Ok(())
    }

    /// `R_GenerateDrawSurfs`.
    fn r_generate_draw_surfs(&mut self) -> Q3Result<()> {
        self.r_add_world_surfaces()?;

        self.r_add_polygon_surfaces();

        // the projection matrix with the minimum zfar, now that the world
        // is bounded; needed before the entities, which use it for lod
        self.r_setup_projection();

        self.r_add_entity_surfaces()
    }

    /// `R_DebugGraphics`: visualization aid for movement clipping
    /// debugging (`r_debugSurface`). The collision model's
    /// `CM_DrawDebugSurface` has no Rust counterpart, so only the GL state
    /// setup is done. ioq3 fix: skipped for `RDF_NOWORLDMODEL` scenes.
    fn r_debug_graphics(&mut self, com: &mut Common) -> Q3Result<()> {
        if self.cvars.r_debug_surface.integer() == 0 {
            return Ok(());
        }
        if self.tr.refdef.rdflags & RDF_NOWORLDMODEL != 0 {
            return Ok(());
        }
        // the render thread can't make callbacks to the main thread
        self.r_sync_render_thread(com)?;

        self.gl_bind(self.tr.white_image);
        self.gl_cull(CullType::FrontSided);
        Ok(())
    }

    /// `R_RenderView`: generates and sorts the draw surfaces of a view
    /// (recursing for portals) and queues a draw surfaces command. `com`
    /// is for `R_DebugGraphics` (`ri.CM_DrawDebugSurface` → `com.cm`, and
    /// the render command flush).
    ///
    /// ioq3 fix: the surface count is clamped to `MAX_DRAWSURFS` before
    /// the view's first surface is subtracted (C could sort past the end
    /// of the array after a wrap-around).
    pub fn r_render_view(&mut self, com: &mut Common, parms: &ViewParms) -> Q3Result<()> {
        if parms.viewport_width <= 0 || parms.viewport_height <= 0 {
            return Ok(());
        }

        self.tr.view_count += 1;

        self.tr.view_parms = *parms;
        self.tr.view_parms.frame_scene_num = self.tr.frame_scene_num;
        self.tr.view_parms.frame_count = self.tr.frame_count;

        let first_draw_surf = self.tr.refdef.num_draw_surfs;

        self.tr.view_count += 1;

        // set view_parms.world
        self.r_rotate_for_viewer();

        self.r_setup_frustum();

        self.r_generate_draw_surfs()?;

        // after an overflow the draw surfaces wrapped around in the buffer:
        // the first surfaces are missing, not the last ones
        let num_draw_surfs = self.tr.refdef.num_draw_surfs.min(MAX_DRAWSURFS);
        let first = first_draw_surf.min(num_draw_surfs);
        self.r_sort_draw_surfs(com, first, num_draw_surfs - first)?;

        // draw main system development information (surface outlines, etc)
        self.r_debug_graphics(com)
    }
}

/// `R_LocalNormalToWorld` with an explicit orientation.
fn local_normal_to_world(ori: &OrientationR, local: Vec3) -> Vec3 {
    let a = &ori.axis;
    Vec3::new(
        local[0] * a[0][0] + local[1] * a[1][0] + local[2] * a[2][0],
        local[0] * a[0][1] + local[1] * a[1][1] + local[2] * a[2][1],
        local[0] * a[0][2] + local[1] * a[1][2] + local[2] * a[2][2],
    )
}

/// The body of `R_CullLocalBox` (without the `r_nocull` check).
pub fn cull_local_box(ori: &OrientationR, frustum: &[Plane; 4], bounds: &[Vec3; 2]) -> i32 {
    // transform into world space
    let mut transformed = [Vec3::ZERO; 8];
    for (i, t) in transformed.iter_mut().enumerate() {
        let v = Vec3::new(
            bounds[i & 1][0],
            bounds[(i >> 1) & 1][1],
            bounds[(i >> 2) & 1][2],
        );
        *t = ori
            .origin
            .ma(v[0], ori.axis[0])
            .ma(v[1], ori.axis[1])
            .ma(v[2], ori.axis[2]);
    }

    // check against the frustum planes
    let mut any_back = false;
    for frust in frustum {
        let mut front = false;
        let mut back = false;
        for t in &transformed {
            if t.dot(frust.normal) > frust.dist {
                front = true;
                if back {
                    break; // a point is in front
                }
            } else {
                back = true;
            }
        }
        if !front {
            // all points were behind one of the planes
            return CULL_OUT;
        }
        any_back |= back;
    }

    if !any_back {
        return CULL_IN; // completely inside the frustum
    }
    CULL_CLIP // partially clipped
}

/// The body of `R_CullPointAndRadius` (without the `r_nocull` check).
pub fn cull_point_and_radius(frustum: &[Plane; 4], pt: Vec3, radius: f32) -> i32 {
    let mut might_be_clipped = false;
    for frust in frustum {
        let dist = pt.dot(frust.normal) - frust.dist;
        if dist < -radius {
            return CULL_OUT;
        } else if dist <= radius {
            might_be_clipped = true;
        }
    }
    if might_be_clipped {
        return CULL_CLIP;
    }
    CULL_IN // completely inside the frustum
}

/// The projection matrix of `R_SetupProjection`, with `fov_*` from the
/// refdef (C promotes the angle math to double).
pub fn setup_projection_matrix(z_near: f32, z_far: f32, fov_x: f32, fov_y: f32) -> [f32; 16] {
    let ymax = (z_near as f64 * (fov_y as f64 * PI / 360.0).tan()) as f32;
    let ymin = -ymax;

    let xmax = (z_near as f64 * (fov_x as f64 * PI / 360.0).tan()) as f32;
    let xmin = -xmax;

    let width = xmax - xmin;
    let height = ymax - ymin;
    let depth = z_far - z_near;

    let mut m = [0.0f32; 16];
    m[0] = 2.0 * z_near / width;
    m[4] = 0.0;
    m[8] = (xmax + xmin) / width; // normally 0
    m[12] = 0.0;

    m[1] = 0.0;
    m[5] = 2.0 * z_near / height;
    m[9] = (ymax + ymin) / height; // normally 0
    m[13] = 0.0;

    m[2] = 0.0;
    m[6] = 0.0;
    m[10] = -(z_far + z_near) / depth;
    m[14] = -2.0 * z_far * z_near / depth;

    m[3] = 0.0;
    m[7] = 0.0;
    m[11] = -1.0;
    m[15] = 0.0;
    m
}

/// The frustum planes of `R_SetupFrustum` for a view orientation.
pub fn setup_frustum(ori: &OrientationR, fov_x: f32, fov_y: f32) -> [Plane; 4] {
    let mut frustum = [Plane::default(); 4];

    // C: ang = fov / 180 * M_PI * 0.5f, a double stored into a float
    let ang = ((fov_x / 180.0) as f64 * PI * 0.5) as f32;
    let xs = (ang as f64).sin() as f32;
    let xc = (ang as f64).cos() as f32;

    frustum[0].normal = (ori.axis[0] * xs).ma(xc, ori.axis[1]);
    frustum[1].normal = (ori.axis[0] * xs).ma(-xc, ori.axis[1]);

    let ang = ((fov_y / 180.0) as f64 * PI * 0.5) as f32;
    let xs = (ang as f64).sin() as f32;
    let xc = (ang as f64).cos() as f32;

    frustum[2].normal = (ori.axis[0] * xs).ma(xc, ori.axis[2]);
    frustum[3].normal = (ori.axis[0] * xs).ma(-xc, ori.axis[2]);

    for f in &mut frustum {
        f.kind = PLANE_NON_AXIAL;
        f.dist = ori.origin.dot(f.normal);
        f.set_signbits();
    }
    frustum
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ident_ori() -> OrientationR {
        OrientationR {
            axis: [
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                Vec3::new(0.0, 0.0, 1.0),
            ],
            ..OrientationR::default()
        }
    }

    #[test]
    fn mult_matrix_identity_and_flip() {
        let mut id = [0.0f32; 16];
        id[0] = 1.0;
        id[5] = 1.0;
        id[10] = 1.0;
        id[15] = 1.0;
        assert_eq!(my_gl_mult_matrix(&id, &S_FLIP_MATRIX), S_FLIP_MATRIX);
        assert_eq!(my_gl_mult_matrix(&S_FLIP_MATRIX, &id), S_FLIP_MATRIX);
    }

    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    #[test]
    fn matrix_preserves_arm64_c_rounding() {
        let mut a = [0.0; 16];
        let mut b = [0.0; 16];
        a[0] = 1.0 + f32::EPSILON;
        a[1] = -1.0;
        b[0] = 1.0 - f32::EPSILON;
        b[4] = 1.0;
        // Exact bits from the macOS release build of myGlMultMatrix.
        assert_eq!(my_gl_mult_matrix(&a, &b)[0].to_bits(), 0xa880_0000);
    }

    #[test]
    fn projection_90_degrees() {
        let m = setup_projection_matrix(4.0, 2048.0, 90.0, 73.739_8);
        // tan(45) = 1: 2 * zNear / (2 * zNear)
        assert!((m[0] - 1.0).abs() < 1e-6, "{}", m[0]);
        assert!((m[5] - 1.333_333).abs() < 1e-4, "{}", m[5]);
        assert_eq!(m[8], 0.0);
        assert_eq!(m[11], -1.0);
        assert_eq!(m[15], 0.0);
        assert!((m[10] - (-(2048.0 + 4.0) / 2044.0)).abs() < 1e-6);
        assert!((m[14] - (-2.0 * 2048.0 * 4.0 / 2044.0)).abs() < 1e-3);
        // a point straight ahead in eye space projects to the center, depth
        // within [-1, 1]
        let (_, clip) = r_transform_model_to_clip(
            Vec3::new(0.0, 0.0, -100.0),
            &{
                let mut id = [0.0f32; 16];
                id[0] = 1.0;
                id[5] = 1.0;
                id[10] = 1.0;
                id[15] = 1.0;
                id
            },
            &m,
        );
        assert_eq!(clip[3], 100.0);
        let vp = ViewParms {
            viewport_width: 640,
            viewport_height: 480,
            ..ViewParms::default()
        };
        let (n, w) = r_transform_clip_to_window(&clip, &vp);
        assert!(n[2] > 0.0 && n[2] < 1.0);
        assert_eq!((w[0], w[1]), (320.0, 240.0));
    }

    #[test]
    fn frustum_and_culling() {
        let ori = ident_ori();
        let frustum = setup_frustum(&ori, 90.0, 90.0);
        // 45 degree planes facing inwards
        let s = std::f32::consts::FRAC_1_SQRT_2;
        assert!((frustum[0].normal[0] - s).abs() < 1e-6 && (frustum[0].normal[1] - s).abs() < 1e-6);
        assert!((frustum[1].normal[1] + s).abs() < 1e-6);
        assert!((frustum[2].normal[2] - s).abs() < 1e-6);
        assert!((frustum[3].normal[2] + s).abs() < 1e-6);
        assert_eq!(frustum[1].signbits, 2);
        assert_eq!(frustum[3].signbits, 4);
        assert!(
            frustum
                .iter()
                .all(|p| p.kind == PLANE_NON_AXIAL && p.dist == 0.0)
        );

        assert_eq!(
            cull_point_and_radius(&frustum, Vec3::new(100.0, 0.0, 0.0), 10.0),
            CULL_IN
        );
        assert_eq!(
            cull_point_and_radius(&frustum, Vec3::new(-100.0, 0.0, 0.0), 10.0),
            CULL_OUT
        );
        assert_eq!(
            cull_point_and_radius(&frustum, Vec3::new(100.0, 100.0, 0.0), 10.0),
            CULL_CLIP
        );

        let inside = [Vec3::new(90.0, -5.0, -5.0), Vec3::new(110.0, 5.0, 5.0)];
        assert_eq!(cull_local_box(&ori, &frustum, &inside), CULL_IN);
        let behind = [Vec3::new(-110.0, -5.0, -5.0), Vec3::new(-90.0, 5.0, 5.0)];
        assert_eq!(cull_local_box(&ori, &frustum, &behind), CULL_OUT);
        let around = [Vec3::new(-10.0, -10.0, -10.0), Vec3::new(10.0, 10.0, 10.0)];
        assert_eq!(cull_local_box(&ori, &frustum, &around), CULL_CLIP);

        // the box moved behind the viewer by the entity orientation
        let moved = OrientationR {
            origin: Vec3::new(-300.0, 0.0, 0.0),
            ..ident_ori()
        };
        assert_eq!(cull_local_box(&moved, &frustum, &inside), CULL_OUT);
    }

    #[test]
    fn rotate_for_entity_view_origin() {
        let mut vp = ViewParms::default();
        vp.ori.origin = Vec3::new(10.0, 0.0, 0.0);
        vp.world.model_matrix[0] = 1.0;
        vp.world.model_matrix[5] = 1.0;
        vp.world.model_matrix[10] = 1.0;
        vp.world.model_matrix[15] = 1.0;
        let mut ent = TrRefEntity::default();
        ent.e.re_type = RT_MODEL;
        ent.e.origin = Vec3::new(0.0, 5.0, 0.0);
        // rotated 90 degrees around z, scaled by 2
        ent.e.axis = [
            Vec3::new(0.0, 2.0, 0.0),
            Vec3::new(-2.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 2.0),
        ];
        ent.e.non_normalized_axes = 1;
        let or = r_rotate_for_entity(&ent, &vp);
        // delta (10, -5, 0) in model axes, then / axis length 2
        assert_eq!(or.view_origin, Vec3::new(-5.0, -10.0, 0.0));
        assert_eq!(or.model_matrix[12], 0.0);
        assert_eq!(or.model_matrix[13], 5.0);
        assert_eq!(or.model_matrix[1], 2.0);

        // non-model entities use the world orientation
        ent.e.re_type = RT_SPRITE;
        vp.world.origin = Vec3::new(1.0, 2.0, 3.0);
        assert_eq!(r_rotate_for_entity(&ent, &vp), vp.world);
    }

    fn ds(sort: u32, id: u32) -> DrawSurf {
        DrawSurf {
            sort,
            surface: SurfaceRef::World(id),
        }
    }

    /// LCG keys with 13 distinct values, so equal keys get reordered.
    fn lcg_keys(n: usize) -> Vec<DrawSurf> {
        let mut seed = 12345u32;
        (0..n as u32)
            .map(|i| {
                seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
                ds((seed >> 16) % 13, i)
            })
            .collect()
    }

    #[test]
    fn qsort_fast_matches_c() {
        // the order the C qsortFast of tr_main.c leaves 200 LCG keys in
        const C_ORDER: [u32; 200] = [
            193, 107, 196, 187, 104, 116, 118, 0, 169, 47, 143, 166, 13, 178, 7, 3, 28, 170, 167,
            42, 168, 138, 161, 39, 165, 26, 176, 141, 56, 76, 195, 199, 148, 71, 145, 130, 109,
            173, 38, 129, 6, 112, 121, 64, 21, 154, 179, 185, 120, 163, 5, 35, 182, 157, 108, 19,
            150, 74, 41, 44, 33, 53, 100, 79, 101, 65, 136, 191, 139, 152, 114, 117, 111, 180, 14,
            127, 63, 59, 134, 144, 62, 125, 126, 83, 164, 198, 25, 106, 36, 115, 184, 77, 70, 86,
            22, 95, 171, 162, 32, 99, 147, 18, 149, 46, 30, 137, 90, 97, 16, 188, 128, 189, 69,
            190, 29, 92, 119, 49, 123, 85, 94, 131, 12, 40, 194, 142, 135, 34, 181, 192, 20, 84,
            61, 48, 80, 172, 133, 98, 57, 4, 155, 58, 54, 55, 105, 158, 17, 186, 9, 96, 174, 151,
            81, 153, 91, 75, 156, 89, 175, 183, 87, 73, 88, 37, 93, 31, 122, 159, 52, 160, 43, 102,
            67, 78, 68, 15, 177, 60, 113, 110, 23, 146, 82, 45, 132, 10, 140, 103, 72, 11, 51, 24,
            50, 8, 124, 27, 2, 197, 66, 1,
        ];
        let mut a = lcg_keys(200);
        qsort_fast(&mut a);
        let ids: Vec<u32> = a
            .iter()
            .map(|d| match d.surface {
                SurfaceRef::World(i) => i,
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(ids, C_ORDER);

        for n in [0usize, 1, 2, 3, 7, 8, 9, 10, 17, 1000, 5000] {
            let mut a = lcg_keys(n);
            qsort_fast(&mut a);
            assert!(a.windows(2).all(|w| w[0].sort <= w[1].sort), "n = {n}");
        }
        // sorted and reverse sorted input
        for rev in [false, true] {
            let mut a: Vec<DrawSurf> = (0..300)
                .map(|i| ds(if rev { 300 - i } else { i } / 3, i))
                .collect();
            qsort_fast(&mut a);
            assert!(a.windows(2).all(|w| w[0].sort <= w[1].sort));
        }
    }

    #[test]
    fn qsort_fast_known_unstable_order() {
        // shortsort swaps the first maximum to the end: equal keys reverse
        let mut a = vec![ds(1, 0), ds(1, 1), ds(0, 2)];
        qsort_fast(&mut a);
        assert_eq!(a, vec![ds(0, 2), ds(1, 1), ds(1, 0)]);
        let mut a = vec![ds(2, 0), ds(1, 1), ds(1, 2), ds(2, 3)];
        qsort_fast(&mut a);
        assert_eq!(a, vec![ds(1, 1), ds(1, 2), ds(2, 3), ds(2, 0)]);
    }

    #[test]
    fn mirror_point_and_vector() {
        // a mirror in the x = 0 plane facing +x
        let surface = Orientation {
            origin: Vec3::ZERO,
            axis: [
                Vec3::new(1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                Vec3::new(0.0, 0.0, 1.0),
            ],
        };
        let camera = Orientation {
            origin: Vec3::ZERO,
            axis: [
                Vec3::new(-1.0, 0.0, 0.0),
                Vec3::new(0.0, 1.0, 0.0),
                Vec3::new(0.0, 0.0, 1.0),
            ],
        };
        assert_eq!(
            r_mirror_point(Vec3::new(5.0, 2.0, 3.0), &surface, &camera),
            Vec3::new(-5.0, 2.0, 3.0)
        );
        assert_eq!(
            r_mirror_vector(Vec3::new(1.0, 1.0, 0.0), &surface, &camera),
            Vec3::new(-1.0, 1.0, 0.0)
        );
    }
}
