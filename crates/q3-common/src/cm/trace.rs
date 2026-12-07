//! Box, point and capsule traces through the collision world.
//!
//! Port of `code/qcommon/cm_trace.c`. Expressions that involve the
//! `double` constant `SURFACE_CLIP_EPSILON` (or `1.0`) are evaluated in
//! `f64`, like the C compiler does.

use q3_shared::math::{Vec3, angle_vectors};
use q3_shared::state::Trace;
use q3_shared::surfaceflags::CONTENTS_BODY;

use super::{CAPSULE_MODEL_HANDLE, ClipHandle, ClipMap, Leaf, LeafList, SURFACE_CLIP_EPSILON, StoreKind};
use crate::error::Q3Result;

const RADIUS_EPSILON: f32 = 1.0;
const MAX_POSITION_LEAFS: usize = 1024;

/// `sphere_t`: used for oriented capsule collision detection.
#[derive(Debug, Clone, Copy, Default)]
pub struct Sphere {
    pub use_: bool,
    pub radius: f32,
    pub halfheight: f32,
    pub offset: Vec3,
}

/// `traceWork_t`.
#[derive(Debug, Clone, Default)]
pub(crate) struct TraceWork {
    pub start: Vec3,
    pub end: Vec3,
    /// Size of the box being swept through the model.
    pub size: [Vec3; 2],
    /// `[signbits][x]` = either `size[0][x]` or `size[1][x]`.
    pub offsets: [Vec3; 8],
    /// Greatest of `abs(size[0])` and `abs(size[1])`.
    pub extents: Vec3,
    /// Enclosing box of start and end surrounded by size.
    pub bounds: [Vec3; 2],
    /// Origin of the model tracing through.
    pub model_origin: Vec3,
    /// ORed contents of the model tracing through.
    pub contents: i32,
    /// Optimized case.
    pub is_point: bool,
    /// Returned from the trace call.
    pub trace: Trace,
    /// Sphere for oriented capsule collision.
    pub sphere: Sphere,
}

impl TraceWork {
    fn set_startsolid(&mut self) {
        self.trace.startsolid = true;
        self.trace.allsolid = true;
        self.trace.fraction = 0.0;
    }

    /// The point of the capsule closest to a plane with this normal, at the
    /// start and the end of the trace.
    #[inline]
    fn capsule_points(&self, normal: Vec3) -> (Vec3, Vec3) {
        if normal.dot(self.sphere.offset) > 0.0 {
            (self.start - self.sphere.offset, self.end - self.sphere.offset)
        } else {
            (self.start + self.sphere.offset, self.end + self.sphere.offset)
        }
    }
}

/// `SquareRootFloat`: the fast inverse square root, two Newton steps.
fn square_root_float(number: f32) -> f32 {
    let x = number * 0.5;
    let y = f32::from_bits(0x5f37_59df_u32.wrapping_sub(number.to_bits() >> 1));
    let y = y * (1.5 - (x * y * y));
    let y = y * (1.5 - (x * y * y));
    number * y
}

/// `CM_DistanceFromLineSquared`.
fn distance_from_line_squared(p: Vec3, lp1: Vec3, lp2: Vec3, dir: Vec3) -> f32 {
    // CM_ProjectPointOntoVector
    let proj = lp1.ma((p - lp1).dot(dir), dir);
    for j in 0..3 {
        if (proj[j] > lp1[j] && proj[j] > lp2[j]) || (proj[j] < lp1[j] && proj[j] < lp2[j]) {
            let t = if (proj[j] - lp1[j]).abs() < (proj[j] - lp2[j]).abs() { p - lp1 } else { p - lp2 };
            return t.length_squared();
        }
    }
    (p - proj).length_squared()
}

#[inline]
fn square(x: f32) -> f32 {
    x * x
}

/// `CreateRotationMatrix`.
fn create_rotation_matrix(angles: Vec3) -> [Vec3; 3] {
    let (f, r, u) = angle_vectors(angles);
    [f, -r, u]
}

/// `RotatePoint`.
fn rotate_point(point: Vec3, m: &[Vec3; 3]) -> Vec3 {
    Vec3::new(m[0].dot(point), m[1].dot(point), m[2].dot(point))
}

/// `TransposeMatrix`.
fn transpose_matrix(m: &[Vec3; 3]) -> [Vec3; 3] {
    let mut t = [Vec3::ZERO; 3];
    for i in 0..3 {
        for j in 0..3 {
            t[i][j] = m[j][i];
        }
    }
    t
}

/// Symmetric half-size and centre offset of a box (`offset`,
/// `symetricSize` in the C code).
fn symmetric(mins: Vec3, maxs: Vec3) -> (Vec3, [Vec3; 2]) {
    let mut offset = Vec3::ZERO;
    let mut size = [Vec3::ZERO; 2];
    for i in 0..3 {
        offset[i] = ((mins[i] + maxs[i]) as f64 * 0.5) as f32;
        size[0][i] = mins[i] - offset[i];
        size[1][i] = maxs[i] - offset[i];
    }
    (offset, size)
}

impl ClipMap {
    // =======================================================================
    // position testing
    // =======================================================================

    /// `CM_TestBoxInBrush`.
    fn test_box_in_brush(&self, tw: &mut TraceWork, brushnum: usize) {
        let brush = &self.brushes[brushnum];
        if brush.num_sides == 0 {
            return;
        }
        // special test for axial
        if tw.bounds[0][0] > brush.bounds[1][0]
            || tw.bounds[0][1] > brush.bounds[1][1]
            || tw.bounds[0][2] > brush.bounds[1][2]
            || tw.bounds[1][0] < brush.bounds[0][0]
            || tw.bounds[1][1] < brush.bounds[0][1]
            || tw.bounds[1][2] < brush.bounds[0][2]
        {
            return;
        }

        // the first six planes are the axial planes, so we only need to
        // test the remainder
        for side in &self.brushsides[brush.first_side + 6..brush.first_side + brush.num_sides] {
            let plane = &self.planes[side.plane];
            let d1 = if tw.sphere.use_ {
                // adjust the plane distance appropriately for radius
                let dist = plane.dist + tw.sphere.radius;
                // find the closest point on the capsule to the plane
                let (startp, _) = tw.capsule_points(plane.normal);
                startp.dot(plane.normal) - dist
            } else {
                // adjust the plane distance appropriately for mins/maxs
                let dist = plane.dist - tw.offsets[plane.signbits as usize].dot(plane.normal);
                tw.start.dot(plane.normal) - dist
            };
            // if completely in front of face, no intersection
            if d1 > 0.0 {
                return;
            }
        }

        // inside this brush
        tw.set_startsolid();
        tw.trace.contents = brush.contents;
    }

    /// `CM_TestInLeaf`.
    fn test_in_leaf(&mut self, tw: &mut TraceWork, leaf: Leaf) {
        // test box position against all brushes in the leaf
        for k in 0..leaf.num_leaf_brushes {
            let brushnum = self.leafbrushes[leaf.first_leaf_brush + k] as usize;
            let b = &mut self.brushes[brushnum];
            if b.checkcount == self.checkcount {
                continue; // already checked this brush in another leaf
            }
            b.checkcount = self.checkcount;
            if b.contents & tw.contents == 0 {
                continue;
            }
            self.test_box_in_brush(tw, brushnum);
            if tw.trace.allsolid {
                return;
            }
        }

        // test against all patches
        if self.cvars.no_curves.integer() == 0 {
            for k in 0..leaf.num_leaf_surfaces {
                let surf = self.leafsurfaces[leaf.first_leaf_surface + k] as usize;
                let checkcount = self.checkcount;
                let Some(patch) = &mut self.surfaces[surf] else { continue };
                if patch.checkcount == checkcount {
                    continue; // already checked this patch in another leaf
                }
                patch.checkcount = checkcount;
                if patch.contents & tw.contents == 0 {
                    continue;
                }
                if patch.pc.position_test(tw) {
                    tw.set_startsolid();
                    tw.trace.contents = patch.contents;
                    return;
                }
            }
        }
    }

    /// Top and bottom sphere centres and radius of the capsule `model`
    /// describes.
    fn capsule_shape(&self, model: ClipHandle) -> Q3Result<(Vec3, f32, f32, f32)> {
        let (mins, maxs) = self.model_bounds(model)?;
        let (offset, size) = symmetric(mins, maxs);
        let halfwidth = size[1][0];
        let halfheight = size[1][2];
        let radius = if halfwidth > halfheight { halfheight } else { halfwidth };
        Ok((offset, radius, halfheight, halfheight - radius))
    }

    /// `CM_TestCapsuleInCapsule`.
    fn test_capsule_in_capsule(&self, tw: &mut TraceWork, model: ClipHandle) -> Q3Result<()> {
        let (offset, radius, _, offs) = self.capsule_shape(model)?;
        let mut top = tw.start + tw.sphere.offset;
        let bottom = tw.start - tw.sphere.offset;

        let r = square(tw.sphere.radius + radius);
        // check if any of the spheres overlap
        let mut p1 = offset;
        p1[2] += offs;
        let mut p2 = offset;
        p2[2] -= offs;
        for (a, b) in [(p1, top), (p1, bottom), (p2, top), (p2, bottom)] {
            if (a - b).length_squared() < r {
                tw.set_startsolid();
            }
        }
        // if between cylinder up and lower bounds
        if (top[2] >= p1[2] && top[2] <= p2[2]) || (bottom[2] >= p1[2] && bottom[2] <= p2[2]) {
            // 2d coordinates
            top[2] = 0.0;
            p1[2] = 0.0;
            // if the cylinders overlap
            if (top - p1).length_squared() < r {
                tw.set_startsolid();
            }
        }
        Ok(())
    }

    /// Replaces the traced box with the capsule `model` describes and the
    /// capsule with a box model, for bounding box vs. capsule collision.
    fn swap_box_and_capsule(&mut self, tw: &mut TraceWork, model: ClipHandle) -> Q3Result<Leaf> {
        // mins maxs of the capsule
        let (mins, maxs) = self.model_bounds(model)?;
        // offset for capsule center
        let (offset, size) = symmetric(mins, maxs);
        tw.start -= offset;
        tw.end -= offset;

        // replace the bounding box with the capsule
        tw.sphere.use_ = true;
        tw.sphere.radius = if size[1][0] > size[1][2] { size[1][2] } else { size[1][0] };
        tw.sphere.halfheight = size[1][2];
        tw.sphere.offset = Vec3::new(0.0, 0.0, size[1][2] - tw.sphere.radius);

        // replace the capsule with the bounding box
        let h = self.temp_box_model(tw.size[0], tw.size[1], false);
        Ok(self.clip_handle_to_model(h)?.leaf)
    }

    /// `CM_TestBoundingBoxInCapsule`.
    fn test_bounding_box_in_capsule(&mut self, tw: &mut TraceWork, model: ClipHandle) -> Q3Result<()> {
        let leaf = self.swap_box_and_capsule(tw, model)?;
        self.test_in_leaf(tw, leaf);
        Ok(())
    }

    /// `CM_PositionTest`.
    fn position_test(&mut self, tw: &mut TraceWork) {
        // identify the leafs we are touching
        let mut mins = tw.start + tw.size[0];
        let mut maxs = tw.start + tw.size[1];
        for i in 0..3 {
            mins[i] -= 1.0;
            maxs[i] += 1.0;
        }
        let mut ll = LeafList::new(mins, maxs, MAX_POSITION_LEAFS, StoreKind::Leafs);

        self.checkcount += 1;
        self.box_leafnums_r(&mut ll, 0);
        self.checkcount += 1;

        // test the contents of the leafs
        for &leafnum in &ll.list {
            self.test_in_leaf(tw, self.leafs[leafnum as usize]);
            if tw.trace.allsolid {
                break;
            }
        }
    }

    // =======================================================================
    // tracing
    // =======================================================================

    /// `CM_TraceThroughBrush`.
    fn trace_through_brush(&self, tw: &mut TraceWork, brushnum: usize) {
        let brush = &self.brushes[brushnum];
        if brush.num_sides == 0 {
            return;
        }

        let mut enter_frac = -1.0f32;
        let mut leave_frac = 1.0f32;
        let mut clipplane = None;
        let mut leadside = None;
        let mut getout = false;
        let mut startout = false;

        // compare the trace against all planes of the brush: find the latest
        // time the trace crosses a plane towards the interior and the
        // earliest time the trace crosses a plane towards the exterior
        for side in &self.brushsides[brush.first_side..brush.first_side + brush.num_sides] {
            let plane = &self.planes[side.plane];
            let (d1, d2) = if tw.sphere.use_ {
                // adjust the plane distance appropriately for radius
                let dist = plane.dist + tw.sphere.radius;
                // find the closest point on the capsule to the plane
                let (startp, endp) = tw.capsule_points(plane.normal);
                (startp.dot(plane.normal) - dist, endp.dot(plane.normal) - dist)
            } else {
                // adjust the plane distance appropriately for mins/maxs
                let dist = plane.dist - tw.offsets[plane.signbits as usize].dot(plane.normal);
                (tw.start.dot(plane.normal) - dist, tw.end.dot(plane.normal) - dist)
            };

            if d2 > 0.0 {
                getout = true; // endpoint is not in solid
            }
            if d1 > 0.0 {
                startout = true;
            }

            // if completely in front of face, no intersection with the
            // entire brush
            if d1 > 0.0 && (d2 as f64 >= SURFACE_CLIP_EPSILON || d2 >= d1) {
                return;
            }
            // if it doesn't cross the plane, the plane isn't relevant
            if d1 <= 0.0 && d2 <= 0.0 {
                continue;
            }

            // crosses face
            if d1 > d2 {
                // enter
                let f = (((d1 as f64 - SURFACE_CLIP_EPSILON) / (d1 - d2) as f64) as f32).max(0.0);
                if f > enter_frac {
                    enter_frac = f;
                    clipplane = Some(plane);
                    leadside = Some(side);
                }
            } else {
                // leave
                let f = (((d1 as f64 + SURFACE_CLIP_EPSILON) / (d1 - d2) as f64) as f32).min(1.0);
                if f < leave_frac {
                    leave_frac = f;
                }
            }
        }

        // all planes have been checked, and the trace was not completely
        // outside the brush
        if !startout {
            // original point was inside brush
            tw.trace.startsolid = true;
            if !getout {
                tw.trace.allsolid = true;
                tw.trace.fraction = 0.0;
                tw.trace.contents = brush.contents;
            }
            return;
        }

        if enter_frac < leave_frac
            && enter_frac > -1.0
            && enter_frac < tw.trace.fraction
            && let (Some(plane), Some(side)) = (clipplane, leadside)
        {
            tw.trace.fraction = enter_frac.max(0.0);
            tw.trace.plane = *plane;
            tw.trace.surface_flags = side.surface_flags;
            tw.trace.contents = brush.contents;
        }
    }

    /// `CM_TraceThroughLeaf`.
    fn trace_through_leaf(&mut self, tw: &mut TraceWork, leaf: Leaf) {
        // trace line against all brushes in the leaf
        for k in 0..leaf.num_leaf_brushes {
            let brushnum = self.leafbrushes[leaf.first_leaf_brush + k] as usize;
            let b = &mut self.brushes[brushnum];
            if b.checkcount == self.checkcount {
                continue; // already checked this brush in another leaf
            }
            b.checkcount = self.checkcount;
            if b.contents & tw.contents == 0 {
                continue;
            }
            // ioq3: CM_BoundsIntersect early out
            if !super::bounds_intersect(tw.bounds[0], tw.bounds[1], b.bounds[0], b.bounds[1]) {
                continue;
            }
            self.trace_through_brush(tw, brushnum);
            if tw.trace.fraction == 0.0 {
                return;
            }
        }

        // trace line against all patches in the leaf
        if self.cvars.no_curves.integer() == 0 {
            let player_curve_clip = self.cvars.player_curve_clip.integer() != 0;
            for k in 0..leaf.num_leaf_surfaces {
                let surf = self.leafsurfaces[leaf.first_leaf_surface + k] as usize;
                let checkcount = self.checkcount;
                let Some(patch) = &mut self.surfaces[surf] else { continue };
                if patch.checkcount == checkcount {
                    continue; // already checked this patch in another leaf
                }
                patch.checkcount = checkcount;
                if patch.contents & tw.contents == 0 {
                    continue;
                }

                // CM_TraceThroughPatch
                let old_frac = tw.trace.fraction;
                patch.pc.trace_through(tw, player_curve_clip);
                if tw.trace.fraction < old_frac {
                    tw.trace.surface_flags = patch.surface_flags;
                    tw.trace.contents = patch.contents;
                }
                if tw.trace.fraction == 0.0 {
                    return;
                }
            }
        }
    }

    /// Stores a hit on a sphere or cylinder surface at `intersection`.
    fn set_round_hit(tw: &mut TraceWork, fraction: f32, mut dir: Vec3, radius: f32, intersection: Vec3) {
        tw.trace.fraction = fraction;
        let scale = 1.0 / (radius + RADIUS_EPSILON);
        dir *= scale;
        tw.trace.plane.normal = dir;
        let intersection = tw.model_origin + intersection;
        tw.trace.plane.dist = dir.dot(intersection);
        tw.trace.contents = CONTENTS_BODY;
    }

    /// `CM_TraceThroughSphere`: the first intersection of the ray with the
    /// sphere.
    fn trace_through_sphere(tw: &mut TraceWork, origin: Vec3, radius: f32, start: Vec3, end: Vec3) {
        // if inside the sphere
        if (start - origin).length_squared() < square(radius) {
            tw.trace.fraction = 0.0;
            tw.trace.startsolid = true;
            // test for allsolid
            if (end - origin).length_squared() < square(radius) {
                tw.trace.allsolid = true;
            }
            return;
        }

        let mut dir = end - start;
        let length = dir.normalize();

        let l1 = distance_from_line_squared(origin, start, end, dir);
        let l2 = (end - origin).length_squared();
        let r = radius as f64 + SURFACE_CLIP_EPSILON;
        // if no intersection with the sphere and the end point is at least
        // an epsilon away
        if l1 >= square(radius) && l2 as f64 > r * r {
            return;
        }

        // | origin - (start + t * dir) | = radius
        // dir is normalized so a = 1
        let v1 = start - origin;
        let b = 2.0f32 * (dir[0] * v1[0] + dir[1] * v1[1] + dir[2] * v1[2]);
        let c = v1[0] * v1[0] + v1[1] * v1[1] + v1[2] * v1[2] - (radius + RADIUS_EPSILON) * (radius + RADIUS_EPSILON);

        let d = b * b - 4.0f32 * c;
        if d > 0.0 {
            let sqrtd = square_root_float(d);
            let mut fraction = (-b - sqrtd) * 0.5f32;
            if fraction < 0.0 {
                fraction = 0.0;
            } else {
                fraction /= length;
            }
            if fraction < tw.trace.fraction {
                let dir = end - start;
                let intersection = start.ma(fraction, dir);
                Self::set_round_hit(tw, fraction, intersection - origin, radius, intersection);
            }
        }
        // d == 0: slide along the sphere; d < 0: no intersection at all
    }

    /// `CM_TraceThroughVerticalCylinder`: the first intersection of the ray
    /// with a cylinder extending `halfheight` above and below `origin`.
    fn trace_through_vertical_cylinder(
        tw: &mut TraceWork,
        origin: Vec3,
        radius: f32,
        halfheight: f32,
        start: Vec3,
        end: Vec3,
    ) {
        // 2d coordinates
        let start2d = Vec3::new(start[0], start[1], 0.0);
        let end2d = Vec3::new(end[0], end[1], 0.0);
        let org2d = Vec3::new(origin[0], origin[1], 0.0);
        // if between lower and upper cylinder bounds
        if start[2] <= origin[2] + halfheight && start[2] >= origin[2] - halfheight {
            // if inside the cylinder
            if (start2d - org2d).length_squared() < square(radius) {
                tw.trace.fraction = 0.0;
                tw.trace.startsolid = true;
                if (end2d - org2d).length_squared() < square(radius) {
                    tw.trace.allsolid = true;
                }
                return;
            }
        }

        let mut dir = end2d - start2d;
        let length = dir.normalize();

        let l1 = distance_from_line_squared(org2d, start2d, end2d, dir);
        let l2 = (end2d - org2d).length_squared();
        let r = radius as f64 + SURFACE_CLIP_EPSILON;
        // if no intersection with the cylinder and the end point is at least
        // an epsilon away
        if l1 >= square(radius) && l2 as f64 > r * r {
            return;
        }

        // dir is normalized so we can use a = 1
        let v1 = start - origin;
        let b = 2.0f32 * (v1[0] * dir[0] + v1[1] * dir[1]);
        let c = v1[0] * v1[0] + v1[1] * v1[1] - (radius + RADIUS_EPSILON) * (radius + RADIUS_EPSILON);

        let d = b * b - 4.0f32 * c;
        if d > 0.0 {
            let sqrtd = square_root_float(d);
            let mut fraction = (-b - sqrtd) * 0.5f32;
            if fraction < 0.0 {
                fraction = 0.0;
            } else {
                fraction /= length;
            }
            if fraction < tw.trace.fraction {
                let dir = end - start;
                let intersection = start.ma(fraction, dir);
                // if the intersection is between the cylinder lower and
                // upper bound
                if intersection[2] <= origin[2] + halfheight && intersection[2] >= origin[2] - halfheight {
                    let mut dir = intersection - origin;
                    dir[2] = 0.0;
                    Self::set_round_hit(tw, fraction, dir, radius, intersection);
                }
            }
        }
    }

    /// `CM_TraceCapsuleThroughCapsule`: capsule vs. capsule collision (not
    /// rotated).
    fn trace_capsule_through_capsule(&self, tw: &mut TraceWork, model: ClipHandle) -> Q3Result<()> {
        let (mins, maxs) = self.model_bounds(model)?;
        // test trace bounds vs. capsule bounds
        if tw.bounds[0][0] > maxs[0] + RADIUS_EPSILON
            || tw.bounds[0][1] > maxs[1] + RADIUS_EPSILON
            || tw.bounds[0][2] > maxs[2] + RADIUS_EPSILON
            || tw.bounds[1][0] < mins[0] - RADIUS_EPSILON
            || tw.bounds[1][1] < mins[1] - RADIUS_EPSILON
            || tw.bounds[1][2] < mins[2] - RADIUS_EPSILON
        {
            return Ok(());
        }
        // top origin and bottom origin of each sphere at start and end of
        // trace
        let starttop = tw.start + tw.sphere.offset;
        let startbottom = tw.start - tw.sphere.offset;
        let endtop = tw.end + tw.sphere.offset;
        let endbottom = tw.end - tw.sphere.offset;

        // calculate top and bottom of the capsule spheres to collide with
        let (offset, radius, halfheight, offs) = self.capsule_shape(model)?;
        let mut top = offset;
        top[2] += offs;
        let mut bottom = offset;
        bottom[2] -= offs;
        // expand radius of spheres
        let radius = radius + tw.sphere.radius;
        // if there is horizontal movement
        if tw.start[0] != tw.end[0] || tw.start[1] != tw.end[1] {
            // height of the expanded cylinder is the height of both
            // cylinders minus the radius of both spheres
            let h = halfheight + tw.sphere.halfheight - radius;
            // if the cylinder has a height
            if h > 0.0 {
                // test for collisions between the cylinders
                let (start, end) = (tw.start, tw.end);
                Self::trace_through_vertical_cylinder(tw, offset, radius, h, start, end);
            }
        }
        // test for collision between the spheres
        Self::trace_through_sphere(tw, top, radius, startbottom, endbottom);
        Self::trace_through_sphere(tw, bottom, radius, starttop, endtop);
        Ok(())
    }

    /// `CM_TraceBoundingBoxThroughCapsule`.
    fn trace_bounding_box_through_capsule(&mut self, tw: &mut TraceWork, model: ClipHandle) -> Q3Result<()> {
        let leaf = self.swap_box_and_capsule(tw, model)?;
        self.trace_through_leaf(tw, leaf);
        Ok(())
    }

    /// `CM_TraceThroughTree`: traverses all the contacted leafs from the
    /// start to the end position. If the trace is a point, they will be
    /// exactly in order, but for larger trace volumes it is possible to hit
    /// something in a later leaf with a smaller intercept fraction.
    fn trace_through_tree(&mut self, tw: &mut TraceWork, num: i32, p1f: f32, p2f: f32, p1: Vec3, p2: Vec3) {
        if tw.trace.fraction <= p1f {
            return; // already hit something nearer
        }
        // if < 0, we are in a leaf node
        if num < 0 {
            self.trace_through_leaf(tw, self.leafs[(-1 - num) as usize]);
            return;
        }

        // find the point distances to the separating plane and the offset
        // for the size of the box
        let node = self.nodes[num as usize];
        let plane = self.planes[node.plane];

        // adjust the plane distance appropriately for mins/maxs
        let (t1, t2, offset) = if plane.kind < 3 {
            let k = plane.kind as usize;
            (p1[k] - plane.dist, p2[k] - plane.dist, tw.extents[k])
        } else {
            let offset = if tw.is_point { 0.0 } else { 2048.0 }; // "this is silly"
            (plane.normal.dot(p1) - plane.dist, plane.normal.dot(p2) - plane.dist, offset)
        };

        // see which sides we need to consider
        if t1 >= offset + 1.0 && t2 >= offset + 1.0 {
            self.trace_through_tree(tw, node.children[0], p1f, p2f, p1, p2);
            return;
        }
        if t1 < -offset - 1.0 && t2 < -offset - 1.0 {
            self.trace_through_tree(tw, node.children[1], p1f, p2f, p1, p2);
            return;
        }

        // put the crosspoint SURFACE_CLIP_EPSILON pixels on the near side
        let (side, mut frac, mut frac2);
        if t1 < t2 {
            let idist = (1.0f64 / (t1 - t2) as f64) as f32;
            side = 1;
            frac2 = (((t1 + offset) as f64 + SURFACE_CLIP_EPSILON) * idist as f64) as f32;
            frac = (((t1 - offset) as f64 + SURFACE_CLIP_EPSILON) * idist as f64) as f32;
        } else if t1 > t2 {
            let idist = (1.0f64 / (t1 - t2) as f64) as f32;
            side = 0;
            frac2 = (((t1 - offset) as f64 - SURFACE_CLIP_EPSILON) * idist as f64) as f32;
            frac = (((t1 + offset) as f64 + SURFACE_CLIP_EPSILON) * idist as f64) as f32;
        } else {
            side = 0;
            frac = 1.0;
            frac2 = 0.0;
        }

        // move up to the node
        frac = frac.clamp(0.0, 1.0);
        let midf = p1f + (p2f - p1f) * frac;
        let mid = Vec3::new(
            p1[0] + frac * (p2[0] - p1[0]),
            p1[1] + frac * (p2[1] - p1[1]),
            p1[2] + frac * (p2[2] - p1[2]),
        );
        self.trace_through_tree(tw, node.children[side], p1f, midf, p1, mid);

        // go past the node
        frac2 = frac2.clamp(0.0, 1.0);
        let midf = p1f + (p2f - p1f) * frac2;
        let mid = Vec3::new(
            p1[0] + frac2 * (p2[0] - p1[0]),
            p1[1] + frac2 * (p2[1] - p1[1]),
            p1[2] + frac2 * (p2[2] - p1[2]),
        );
        self.trace_through_tree(tw, node.children[side ^ 1], midf, p2f, mid, p2);
    }

    /// `CM_Trace`.
    #[allow(clippy::too_many_arguments)]
    fn trace(
        &mut self,
        start: Vec3,
        end: Vec3,
        mins: Vec3,
        maxs: Vec3,
        model: ClipHandle,
        origin: Vec3,
        brushmask: i32,
        capsule: bool,
        sphere: Option<Sphere>,
    ) -> Q3Result<Trace> {
        let leaf = self.clip_handle_to_model(model)?.leaf;

        self.checkcount += 1; // for multi-check avoidance

        // fill in a default trace
        let mut tw = TraceWork::default();
        tw.trace.fraction = 1.0; // assume it goes the entire distance
        tw.model_origin = origin;

        if self.nodes.is_empty() {
            return Ok(Self::empty_trace()); // map not loaded, shouldn't happen
        }

        // set basic parms
        tw.contents = brushmask;

        // adjust so that mins and maxs are always symmetric, which avoids
        // some complications with plane expanding of rotated bmodels
        let (offset, size) = symmetric(mins, maxs);
        tw.size = size;
        tw.start = start + offset;
        tw.end = end + offset;

        // if a sphere is already specified
        tw.sphere = sphere.unwrap_or_else(|| {
            let radius = if tw.size[1][0] > tw.size[1][2] { tw.size[1][2] } else { tw.size[1][0] };
            Sphere {
                use_: capsule,
                radius,
                halfheight: tw.size[1][2],
                offset: Vec3::new(0.0, 0.0, tw.size[1][2] - radius),
            }
        });

        // tw.offsets[signbits] = vector to the appropriate corner from origin
        for (bits, o) in tw.offsets.iter_mut().enumerate() {
            for axis in 0..3 {
                o[axis] = tw.size[(bits >> axis) & 1][axis];
            }
        }

        // calculate bounds
        for i in 0..3 {
            let (lo, hi) = if tw.start[i] < tw.end[i] { (tw.start[i], tw.end[i]) } else { (tw.end[i], tw.start[i]) };
            if tw.sphere.use_ {
                let r = tw.sphere.offset[i].abs() + tw.sphere.radius;
                tw.bounds[0][i] = lo - r;
                tw.bounds[1][i] = hi + r;
            } else {
                tw.bounds[0][i] = lo + tw.size[0][i];
                tw.bounds[1][i] = hi + tw.size[1][i];
            }
        }

        if start == end {
            // position test special case
            if model != 0 {
                if model == CAPSULE_MODEL_HANDLE {
                    if tw.sphere.use_ {
                        self.test_capsule_in_capsule(&mut tw, model)?;
                    } else {
                        self.test_bounding_box_in_capsule(&mut tw, model)?;
                    }
                } else {
                    self.test_in_leaf(&mut tw, leaf);
                }
            } else {
                self.position_test(&mut tw);
            }
        } else {
            // point special case
            if tw.size[0] == Vec3::ZERO {
                tw.is_point = true;
                tw.extents = Vec3::ZERO;
            } else {
                tw.is_point = false;
                tw.extents = tw.size[1];
            }

            // general sweeping through world
            if model != 0 {
                if model == CAPSULE_MODEL_HANDLE {
                    if tw.sphere.use_ {
                        self.trace_capsule_through_capsule(&mut tw, model)?;
                    } else {
                        self.trace_bounding_box_through_capsule(&mut tw, model)?;
                    }
                } else {
                    self.trace_through_leaf(&mut tw, leaf);
                }
            } else {
                let (s, e) = (tw.start, tw.end);
                self.trace_through_tree(&mut tw, 0, 0.0, 1.0, s, e);
            }
        }

        // generate endpos from the original, unmodified start/end
        if tw.trace.fraction == 1.0 {
            tw.trace.endpos = end;
        } else {
            for i in 0..3 {
                tw.trace.endpos[i] = start[i] + tw.trace.fraction * (end[i] - start[i]);
            }
        }
        Ok(tw.trace)
    }

    /// `CM_BoxTrace`.
    #[allow(clippy::too_many_arguments)] // mirrors the C signature
    pub fn box_trace(
        &mut self,
        start: Vec3,
        end: Vec3,
        mins: Vec3,
        maxs: Vec3,
        model: ClipHandle,
        brushmask: i32,
        capsule: bool,
    ) -> Q3Result<Trace> {
        self.trace(start, end, mins, maxs, model, Vec3::ZERO, brushmask, capsule, None)
    }

    /// `CM_TransformedBoxTrace`: handles offsetting and rotation of the end
    /// points for moving and rotating entities.
    #[allow(clippy::too_many_arguments)]
    pub fn transformed_box_trace(
        &mut self,
        start: Vec3,
        end: Vec3,
        mins: Vec3,
        maxs: Vec3,
        model: ClipHandle,
        brushmask: i32,
        origin: Vec3,
        angles: Vec3,
        capsule: bool,
    ) -> Q3Result<Trace> {
        // adjust so that mins and maxs are always symmetric, which avoids
        // some complications with plane expanding of rotated bmodels
        let (offset, size) = symmetric(mins, maxs);
        // subtract origin offset
        let mut start_l = start + offset - origin;
        let mut end_l = end + offset - origin;

        // rotate start and end into the model's frame of reference
        let rotated =
            model != super::BOX_MODEL_HANDLE && (angles[0] != 0.0 || angles[1] != 0.0 || angles[2] != 0.0);

        let halfwidth = size[1][0];
        let halfheight = size[1][2];
        let radius = if halfwidth > halfheight { halfheight } else { halfwidth };
        let t = halfheight - radius;
        let mut sphere = Sphere { use_: capsule, radius, halfheight, offset: Vec3::ZERO };

        let mut matrix = [Vec3::ZERO; 3];
        if rotated {
            // rotation on the trace line (start-end) instead of rotating the
            // bmodel. This is still incorrect for bounding boxes because the
            // box swept through the model is not rotated, but correct for
            // capsules since a capsule itself is rotated too.
            matrix = create_rotation_matrix(angles);
            start_l = rotate_point(start_l, &matrix);
            end_l = rotate_point(end_l, &matrix);
            // rotated sphere offset for capsule
            sphere.offset = Vec3::new(matrix[0][2] * t, -matrix[1][2] * t, matrix[2][2] * t);
        } else {
            sphere.offset = Vec3::new(0.0, 0.0, t);
        }

        // sweep the box through the model
        let mut trace = self.trace(start_l, end_l, size[0], size[1], model, origin, brushmask, capsule, Some(sphere))?;

        // if the bmodel was rotated and there was a collision
        if rotated && trace.fraction != 1.0 {
            // rotation of bmodel collision plane
            trace.plane.normal = rotate_point(trace.plane.normal, &transpose_matrix(&matrix));
        }

        // re-calculate the end position of the trace because the endpos
        // calculated by CM_Trace could be rotated and have an offset
        for i in 0..3 {
            trace.endpos[i] = start[i] + trace.fraction * (end[i] - start[i]);
        }
        Ok(trace)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_sqrt() {
        for v in [1.0f32, 2.0, 100.0, 12345.678] {
            assert!((square_root_float(v) - v.sqrt()).abs() < v.sqrt() * 1e-5);
        }
    }

    #[test]
    fn corner_offsets() {
        let mut tw = TraceWork {
            size: [Vec3::new(-1.0, -2.0, -3.0), Vec3::new(1.0, 2.0, 3.0)],
            ..Default::default()
        };
        for (bits, o) in tw.offsets.iter_mut().enumerate() {
            for axis in 0..3 {
                o[axis] = tw.size[(bits >> axis) & 1][axis];
            }
        }
        assert_eq!(tw.offsets[0], Vec3::new(-1.0, -2.0, -3.0));
        assert_eq!(tw.offsets[5], Vec3::new(1.0, -2.0, 3.0));
        assert_eq!(tw.offsets[6], Vec3::new(-1.0, 2.0, 3.0));
    }
}
