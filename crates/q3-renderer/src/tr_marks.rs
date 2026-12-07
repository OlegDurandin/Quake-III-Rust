//! Mark (decal) fragments: projects a polygon onto world surfaces. Port of
//! `tr_marks.c`. Group B.

use q3_client::refapi::MarkFragment;
use q3_shared::math::{Vec3, add_point_to_bounds, clear_bounds};
use q3_shared::surfaceflags::{CONTENTS_FOG, SURF_NOIMPACT, SURF_NOMARKS};

use crate::native_math::{render_cross, render_dot, render_mul_add, render_normalize_fast};
use crate::{CONTENTS_NODE, SIDE_BACK, SIDE_FRONT, SIDE_ON, SurfaceData, TrRenderer, World};

/// `MAX_VERTS_ON_POLY`.
const MAX_VERTS_ON_POLY: usize = 64;

/// `MARKER_OFFSET`: how far fragments are pushed off the surface (0).
const MARKER_OFFSET: f32 = 0.0;

/// The surface list size of `R_MarkFragments`.
const MAX_MARK_SURFACES: usize = 64;

type Poly = [Vec3; MAX_VERTS_ON_POLY];

/// `R_ChopPolyBehindPlane`: the part of `input` in front of the plane
/// (`out` gets at most two more points than `input`). Returns the point
/// count of `out`.
fn r_chop_poly_behind_plane(
    input: &[Vec3],
    out: &mut Poly,
    normal: Vec3,
    dist: f32,
    epsilon: f32,
) -> usize {
    let num_in = input.len();
    // don't clip if it might overflow
    if num_in >= MAX_VERTS_ON_POLY - 2 {
        return 0;
    }

    let mut dists = [0f32; MAX_VERTS_ON_POLY + 4];
    let mut sides = [0i32; MAX_VERTS_ON_POLY + 4];
    let mut counts = [0usize; 3];

    // determine sides for each point
    for (i, p) in input.iter().enumerate() {
        let dot = render_dot(*p, normal) - dist;
        dists[i] = dot;
        sides[i] = if dot > epsilon {
            SIDE_FRONT
        } else if dot < -epsilon {
            SIDE_BACK
        } else {
            SIDE_ON
        };
        counts[sides[i] as usize] += 1;
    }
    sides[num_in] = sides[0];
    dists[num_in] = dists[0];

    if counts[0] == 0 {
        return 0;
    }
    if counts[1] == 0 {
        out[..num_in].copy_from_slice(input);
        return num_in;
    }

    let mut num_out = 0;
    for i in 0..num_in {
        let p1 = input[i];

        if sides[i] == SIDE_ON {
            out[num_out] = p1;
            num_out += 1;
            continue;
        }

        if sides[i] == SIDE_FRONT {
            out[num_out] = p1;
            num_out += 1;
        }

        if sides[i + 1] == SIDE_ON || sides[i + 1] == sides[i] {
            continue;
        }

        // generate a split point
        let p2 = input[(i + 1) % num_in];
        let d = dists[i] - dists[i + 1];
        let dot = if d == 0.0 { 0.0 } else { dists[i] / d };

        let mut clip = Vec3::ZERO;
        for j in 0..3 {
            clip[j] = render_mul_add(dot, p2[j] - p1[j], p1[j]);
        }
        out[num_out] = clip;
        num_out += 1;
    }
    num_out
}

/// The output of `R_MarkFragments` while it is filled.
struct MarkOutput<'a> {
    point_buffer: &'a mut [Vec3],
    fragment_buffer: &'a mut [MarkFragment],
    returned_points: usize,
    returned_fragments: usize,
}

impl MarkOutput<'_> {
    /// No more room for fragments.
    fn full(&self) -> bool {
        self.returned_fragments >= self.fragment_buffer.len()
    }
}

/// `R_AddMarkFragments`: chops the polygon `clip_points[0][..num]` by all
/// the bounding planes of the projected polygon and adds what is left as
/// a fragment.
fn r_add_mark_fragments(
    num_clip_points: usize,
    clip_points: &mut [Poly; 2],
    normals: &[Vec3],
    dists: &[f32],
    out: &mut MarkOutput,
) {
    let mut num = num_clip_points;
    let mut ping_pong = 0;
    for (normal, dist) in normals.iter().zip(dists) {
        let (a, b) = clip_points.split_at_mut(1);
        let (src, dst) = if ping_pong == 0 {
            (&a[0], &mut b[0])
        } else {
            (&b[0], &mut a[0])
        };
        num = r_chop_poly_behind_plane(&src[..num], dst, *normal, *dist, 0.5);
        ping_pong ^= 1;
        if num == 0 {
            break;
        }
    }
    // completely clipped away?
    if num == 0 {
        return;
    }

    // add this fragment to the returned list
    if num + out.returned_points > out.point_buffer.len() {
        return; // not enough space for this polygon
    }
    // not in C (which writes past the array): no room for a fragment
    if out.full() {
        return;
    }

    let first = out.returned_points;
    out.fragment_buffer[out.returned_fragments] = MarkFragment {
        first_point: first as i32,
        num_points: num as i32,
    };
    out.point_buffer[first..first + num].copy_from_slice(&clip_points[ping_pong][..num]);
    out.returned_points += num;
    out.returned_fragments += 1;
}

/// `R_BoxSurfaces_r`: the world surfaces in the leafs the box touches
/// that can take marks, at most `list_size` (each marked with
/// `view_count`).
#[allow(clippy::too_many_arguments)]
fn r_box_surfaces_r(
    world: &mut World,
    shaders: &[crate::Shader],
    view_count: i32,
    node: usize,
    mins: Vec3,
    maxs: Vec3,
    list: &mut Vec<usize>,
    list_size: usize,
    dir: Vec3,
) {
    // do the tail recursion in a loop
    let mut node = node;
    while world.nodes[node].contents == CONTENTS_NODE {
        let n = world.nodes[node];
        let s = world.planes[n.plane].box_on_side(mins, maxs);
        if s == 1 {
            node = n.children[0];
        } else if s == 2 {
            node = n.children[1];
        } else {
            r_box_surfaces_r(
                world,
                shaders,
                view_count,
                n.children[0],
                mins,
                maxs,
                list,
                list_size,
                dir,
            );
            node = n.children[1];
        }
    }

    // add the individual surfaces
    let n = world.nodes[node];
    for m in n.first_mark_surface..n.first_mark_surface + n.num_mark_surfaces {
        if list.len() >= list_size {
            break;
        }
        let si = world.mark_surfaces[m];
        let surf = &mut world.surfaces[si];
        let shader = &shaders[surf.shader];
        // check if the surface has NOIMPACT or NOMARKS set
        if (shader.surface_flags & (SURF_NOIMPACT | SURF_NOMARKS)) != 0
            || (shader.content_flags & CONTENTS_FOG) != 0
        {
            surf.view_count = view_count;
        } else {
            match &surf.data {
                // extra check for surfaces to avoid list overflows
                SurfaceData::Face(f) => {
                    // the face plane should go through the box
                    let s = f.plane.box_on_side(mins, maxs);
                    if s == 1 || s == 2 {
                        surf.view_count = view_count;
                    } else if render_dot(f.plane.normal, dir) as f64 > -0.5 {
                        // don't add faces that make sharp angles with the
                        // projection direction
                        surf.view_count = view_count;
                    }
                }
                SurfaceData::Grid(_) => {}
                _ => surf.view_count = view_count,
            }
        }
        // check the viewCount because the surface may have already been
        // added if it spans multiple leafs
        if surf.view_count != view_count {
            surf.view_count = view_count;
            list.push(si);
        }
    }
}

impl TrRenderer {
    /// `R_MarkFragments`: clips the polygon `points` projected along
    /// `projection` against the world; fills `point_buffer` and
    /// `fragment_buffer` (their lengths are `maxPoints` / `maxFragments`)
    /// and returns the number of fragments.
    ///
    /// ioq3 fix: no points, no fragments. Marks on triangle soups (ioq3's
    /// `r_marksOnTriangleMeshes`) are not added.
    pub fn r_mark_fragments(
        &mut self,
        points: &[Vec3],
        projection: Vec3,
        point_buffer: &mut [Vec3],
        fragment_buffer: &mut [MarkFragment],
    ) -> i32 {
        if points.is_empty() {
            return 0;
        }
        // increment view count for double check prevention
        self.tr.view_count += 1;
        let view_count = self.tr.view_count;

        let projection_dir = projection.normalized().0;
        // find all the brushes that are to be considered
        let (mut mins, mut maxs) = clear_bounds();
        for &p in points {
            add_point_to_bounds(p, &mut mins, &mut maxs);
            add_point_to_bounds(p + projection, &mut mins, &mut maxs);
            // make sure we get all the leafs (also the one(s) in front of
            // the hit surface)
            add_point_to_bounds(p.ma(-20.0, projection_dir), &mut mins, &mut maxs);
        }

        let num_points = points.len().min(MAX_VERTS_ON_POLY);
        // the bounding planes of the projected polygon
        let mut normals = Vec::with_capacity(num_points + 2);
        let mut dists = Vec::with_capacity(num_points + 2);
        for i in 0..num_points {
            let v1 = points[(i + 1) % num_points] - points[i];
            let v2 = points[i] - (points[i] + projection);
            let mut n = render_cross(v1, v2);
            render_normalize_fast(&mut n);
            dists.push(render_dot(n, points[i]));
            normals.push(n);
        }
        // near and far clipping planes for the projection
        normals.push(projection_dir);
        dists.push(render_dot(projection_dir, points[0]) - 32.0);
        let back = Vec3::ZERO - projection_dir;
        normals.push(back);
        dists.push(render_dot(back, points[0]) - 20.0);

        let Some(world) = self.tr.world.as_deref_mut() else {
            return 0;
        };
        let mut surfaces = Vec::with_capacity(MAX_MARK_SURFACES);
        r_box_surfaces_r(
            world,
            &self.tr.shaders,
            view_count,
            0,
            mins,
            maxs,
            &mut surfaces,
            MAX_MARK_SURFACES,
            projection_dir,
        );

        let mut out = MarkOutput {
            point_buffer,
            fragment_buffer,
            returned_points: 0,
            returned_fragments: 0,
        };
        let mut clip_points: [Poly; 2] = [[Vec3::ZERO; MAX_VERTS_ON_POLY]; 2];

        for &si in &surfaces {
            match &world.surfaces[si].data {
                SurfaceData::Grid(cv) => {
                    for m in 0..cv.height.saturating_sub(1) {
                        for n in 0..cv.width.saturating_sub(1) {
                            // Triangulate the grid and chop all triangles
                            // within the bounding planes. LOD is not taken
                            // into account (MARKER_OFFSET along the vertex
                            // normals would hide most LOD problems).
                            let base = m * cv.width + n;
                            let dv = |k: usize| {
                                let v = &cv.verts[base + k];
                                v.xyz.ma(MARKER_OFFSET, v.normal)
                            };

                            for (tri, limit) in [
                                ([0, cv.width, 1], -0.1),
                                ([1, cv.width, cv.width + 1], -0.05),
                            ] {
                                for (j, &k) in tri.iter().enumerate() {
                                    clip_points[0][j] = dv(k);
                                }
                                // check the normal of this triangle
                                let v1 = clip_points[0][0] - clip_points[0][1];
                                let v2 = clip_points[0][2] - clip_points[0][1];
                                let mut normal = render_cross(v1, v2);
                                render_normalize_fast(&mut normal);
                                if (render_dot(normal, projection_dir) as f64) < limit {
                                    // add the fragments of this triangle
                                    r_add_mark_fragments(
                                        3,
                                        &mut clip_points,
                                        &normals,
                                        &dists,
                                        &mut out,
                                    );
                                    if out.full() {
                                        return out.returned_fragments as i32; // no space for more
                                    }
                                }
                            }
                        }
                    }
                }
                SurfaceData::Face(surf) => {
                    // check the normal of this face
                    if render_dot(surf.plane.normal, projection_dir) as f64 > -0.5 {
                        continue;
                    }
                    for tri in surf.indices.as_chunks::<3>().0 {
                        for (j, &index) in tri.iter().enumerate() {
                            let v = &surf.points[index as usize];
                            clip_points[0][j] =
                                Vec3::new(v[0], v[1], v[2]).ma(MARKER_OFFSET, surf.plane.normal);
                        }
                        // add the fragments of this face
                        r_add_mark_fragments(3, &mut clip_points, &normals, &dists, &mut out);
                        if out.full() {
                            return out.returned_fragments as i32; // no space for more
                        }
                    }
                }
                // ignore all other world surfaces
                _ => {}
            }
        }
        out.returned_fragments as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tr_bsp::tests::load_q3dm17;
    use crate::tr_world::tests::NoWindow;

    #[test]
    fn chop() {
        let square = [
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(10.0, 0.0, 0.0),
            Vec3::new(10.0, 10.0, 0.0),
            Vec3::new(0.0, 10.0, 0.0),
        ];
        let mut out = [Vec3::ZERO; MAX_VERTS_ON_POLY];
        // keep x >= 5
        let n = r_chop_poly_behind_plane(&square, &mut out, Vec3::new(1.0, 0.0, 0.0), 5.0, 0.5);
        assert_eq!(n, 4);
        assert!(out[..n].iter().all(|p| p[0] >= 5.0));
        // all in front / all behind
        assert_eq!(
            r_chop_poly_behind_plane(&square, &mut out, Vec3::new(1.0, 0.0, 0.0), -5.0, 0.5),
            4
        );
        assert_eq!(
            r_chop_poly_behind_plane(&square, &mut out, Vec3::new(1.0, 0.0, 0.0), 50.0, 0.5),
            0
        );
    }

    #[test]
    fn marks_on_q3dm17_floor() {
        let Some((w, _)) = load_q3dm17() else {
            return;
        };
        // a floor face (normal straight up) with some triangles
        let (center, z) = w
            .surfaces
            .iter()
            .find_map(|s| match &s.data {
                SurfaceData::Face(f) if f.plane.normal[2] > 0.99 && f.points.len() >= 4 => {
                    let mut c = Vec3::ZERO;
                    for p in &f.points {
                        c += Vec3::new(p[0], p[1], p[2]);
                    }
                    let c = c * (1.0 / f.points.len() as f32);
                    Some((c, f.plane.dist))
                }
                _ => None,
            })
            .expect("a floor");
        let mut r = TrRenderer::new(Box::new(NoWindow));
        let num_shaders = w.shaders.len() + 1;
        r.tr.world = Some(Box::new(w));
        r.tr.shaders = vec![crate::Shader::default(); num_shaders.max(512)];
        // fix the mock shader indexes (MockEnv hands out 1..)
        let max_shader = r.world().surfaces.iter().map(|s| s.shader).max().unwrap();
        r.tr.shaders
            .resize(max_shader + 1, crate::Shader::default());

        // a small quad just above the floor, projected down (clockwise as
        // seen from above, the winding the cgame uses for its marks)
        let p = center + Vec3::new(0.0, 0.0, 1.0);
        let quad = [
            p + Vec3::new(-2.0, -2.0, 0.0),
            p + Vec3::new(-2.0, 2.0, 0.0),
            p + Vec3::new(2.0, 2.0, 0.0),
            p + Vec3::new(2.0, -2.0, 0.0),
        ];
        let mut points = vec![Vec3::ZERO; 384];
        let mut frags = vec![MarkFragment::default(); 128];
        let n = r.r_mark_fragments(&quad, Vec3::new(0.0, 0.0, -16.0), &mut points, &mut frags);
        assert!(n >= 1, "no fragments");
        let f = frags[0];
        assert!(f.num_points >= 3);
        for q in &points[f.first_point as usize..(f.first_point + f.num_points) as usize] {
            assert!((q[2] - z).abs() < 0.01, "{q:?} vs floor {z}");
        }
        // no room: nothing written
        let n = r.r_mark_fragments(&quad, Vec3::new(0.0, 0.0, -16.0), &mut points, &mut []);
        assert_eq!(n, 0);
        assert_eq!(
            r.r_mark_fragments(&[], Vec3::ZERO, &mut points, &mut frags),
            0
        );
    }
}
