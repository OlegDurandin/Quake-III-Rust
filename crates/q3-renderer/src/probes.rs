//! Reflection probes (our extension): points in the open space of the
//! map from which the back end captures cube maps of the world, for
//! reflections of what is off screen (`r_probes` of the `next` renderer,
//! [`crate::Backend::probe_face_size`]).
//!
//! When the first world view after a map load is rendered, [`place`]
//! puts probes on a grid over the world: points in a leaf of the map
//! (not outside or in solid) at least [`CLEARANCE`] units from any wall,
//! the grid coarsened until there are at most [`MAX_PROBES`]. Each probe
//! gets a box, the distances to the walls along the six axes, so the back
//! end can correct a reflection for where the reflecting point is in the
//! room (parallax-corrected cube maps), and every cell of a coarse grid
//! over the map names the nearest probe it can see, so a point takes its
//! reflection from its own room. Walls are found with the rays of
//! [`crate::light_bounce`].
//!
//! The faces are then rendered as ordinary views of the world, without
//! entities, dynamic lights or the camera's effects, [`FACES_PER_FRAME`]
//! a frame (a frame has room for 65536 draw surfaces); a view's
//! `TrRefdef::probe_layer` tells the back end which face of which probe
//! it is.

use std::rc::Rc;

use q3_shared::math::Vec3;

use crate::light_bounce::{Bvh, parallel, solid_bvh};
use crate::tr_world::r_point_in_leaf;
use crate::{Shader, World};

/// The most probes a map gets.
pub const MAX_PROBES: usize = 64;
/// How near a probe may be to a wall.
pub const CLEARANCE: f32 = 24.0;
/// The spacing of the probe grid to start with.
pub const SPACING: f32 = 320.0;
/// How far a probe's box reaches at most.
pub const REACH: f32 = 2048.0;
/// The largest side of the cell grid, in cells.
pub const MAX_CELLS: usize = 96;
/// Cube faces rendered a frame.
pub const FACES_PER_FRAME: usize = 12;

/// A probe.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Probe {
    pub origin: [f32; 3],
    /// The box of the room around it: the walls along each axis.
    pub mins: [f32; 3],
    pub maxs: [f32; 3],
}

/// The probes of a map.
#[derive(Debug, Clone, PartialEq)]
pub struct ProbeSet {
    /// The map (`world.name`).
    pub world: String,
    /// The side of a cube face in pixels.
    pub size: u32,
    pub probes: Vec<Probe>,
    /// The cell grid: its lowest corner, the side of a cell, the cells
    /// along each axis, and the probe of each cell (x fastest).
    pub grid_origin: [f32; 3],
    pub cell: f32,
    pub dims: [u32; 3],
    pub cells: Vec<u8>,
}

/// The view of face `face` (0..6: +x, -x, +y, -y, +z, -z) of a cube map:
/// Quake's forward, left and up axes. Cube maps are sampled with
/// [`cube_dir`] of the world direction: the faces of a cube map are left
/// handed and a view is right handed, so one axis is mirrored.
pub fn face_axes(face: usize) -> [[f32; 3]; 3] {
    // the face's forward, right and up in cube space (the cube map
    // convention: +x looks along +x with -z to the right and +y up, ...)
    let (f, r, u) = match face {
        0 => ([1.0, 0.0, 0.0], [0.0, 0.0, -1.0], [0.0, 1.0, 0.0]),
        1 => ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
        2 => ([0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, -1.0]),
        3 => ([0.0, -1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        4 => ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        _ => ([0.0, 0.0, -1.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    };
    // into the world (cube_dir is its own inverse); left = -right
    let m = |v: [f32; 3]| cube_dir(v);
    let r = m(r);
    [m(f), [-r[0], -r[1], -r[2]], m(u)]
}

/// A world direction as the direction to sample a probe's cube map with
/// (x mirrored).
pub fn cube_dir(v: [f32; 3]) -> [f32; 3] {
    [-v[0], v[1], v[2]]
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// The distance to the first wall from `o` along unit `d` (up to
/// `reach`), and whether its back was hit (`o` is inside solid).
fn wall(bvh: &Bvh, o: [f32; 3], d: [f32; 3], reach: f32) -> (f32, bool) {
    match bvh.intersect(o, d, reach) {
        Some(h) => (h.t, bvh.back(&h, d)),
        None => (reach, false),
    }
}

const AXES: [[f32; 3]; 6] = [[1.0, 0.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, 1.0], [0.0, 0.0, -1.0]];

/// Whether the segment `a`..`b` crosses no wall.
fn sees(bvh: &Bvh, a: [f32; 3], b: [f32; 3]) -> bool {
    let d = dist(a, b);
    if d < 1e-3 {
        return true;
    }
    let dir = [(b[0] - a[0]) / d, (b[1] - a[1]) / d, (b[2] - a[2]) / d];
    bvh.intersect(a, dir, d).is_none()
}

/// The probes of `world` (module docs), with faces of `size` pixels.
pub fn place(world: &World, shaders: &[Shader], size: u32) -> ProbeSet {
    let bvh = solid_bvh(world, shaders);
    let empty = ProbeSet { world: world.name.clone(), size, probes: Vec::new(), grid_origin: [0.0; 3], cell: 1.0, dims: [0; 3], cells: Vec::new() };
    let Some(b) = world.bmodels.first() else { return empty };
    let (lo, hi) = (b.bounds[0], b.bounds[1]);
    if world.nodes.is_empty() || (0..3).any(|i| hi[i] <= lo[i]) {
        return empty;
    }
    let in_map = |p: [f32; 3]| {
        let leaf = &world.nodes[r_point_in_leaf(world, Vec3::new(p[0], p[1], p[2]))];
        leaf.cluster >= 0
    };
    // the grid, coarsened until the probes fit
    let mut spacing = SPACING;
    let mut probes = Vec::new();
    for _ in 0..16 {
        let n: [usize; 3] = std::array::from_fn(|i| (((hi[i] - lo[i]) / spacing).floor() as usize).max(1));
        let points: Vec<[f32; 3]> = (0..n[0] * n[1] * n[2])
            .map(|k| {
                let c = [k % n[0], (k / n[0]) % n[1], k / (n[0] * n[1])];
                std::array::from_fn(|i| lo[i] + (hi[i] - lo[i]) * (c[i] as f32 + 0.5) / n[i] as f32)
            })
            .filter(|&p| in_map(p))
            .collect();
        let found = parallel(points.len(), |k| {
            let p = points[k];
            let mut mins = p;
            let mut maxs = p;
            for (a, d) in AXES.iter().enumerate() {
                let (t, back) = wall(&bvh, p, *d, REACH);
                if back || t < CLEARANCE {
                    return None;
                }
                let axis = a / 2;
                if a % 2 == 0 {
                    maxs[axis] = p[axis] + t;
                } else {
                    mins[axis] = p[axis] - t;
                }
            }
            Some(Probe { origin: p, mins, maxs })
        });
        probes = found.into_iter().flatten().collect();
        if probes.len() <= MAX_PROBES {
            break;
        }
        spacing *= 1.25;
    }
    probes.truncate(MAX_PROBES);
    if probes.is_empty() {
        return empty;
    }

    // the cells: the nearest probe each sees, else the nearest
    let side = (0..3).map(|i| hi[i] - lo[i]).fold(0.0f32, f32::max);
    let cell = (side / MAX_CELLS as f32).max(64.0);
    let dims: [u32; 3] = std::array::from_fn(|i| (((hi[i] - lo[i]) / cell).ceil() as u32).max(1));
    let count = (dims[0] * dims[1] * dims[2]) as usize;
    let cells = parallel(count, |k| {
        let c = [k % dims[0] as usize, (k / dims[0] as usize) % dims[1] as usize, k / (dims[0] * dims[1]) as usize];
        let p: [f32; 3] = std::array::from_fn(|i| lo[i] + (c[i] as f32 + 0.5) * cell);
        let mut order: Vec<(f32, usize)> = probes.iter().enumerate().map(|(i, pr)| (dist(p, pr.origin), i)).collect();
        order.sort_by(|a, b| a.0.total_cmp(&b.0));
        let nearest = order[0].1;
        order.iter().take(8).find(|&&(_, i)| sees(&bvh, p, probes[i].origin)).map_or(nearest, |&(_, i)| i) as u8
    });
    ProbeSet { world: world.name.clone(), size, probes, grid_origin: [lo[0], lo[1], lo[2]], cell, dims, cells }
}

/// Where the capture of a map's probes is.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProbeCapture {
    /// The probes of the map loaded (`None` until its first world view).
    pub set: Option<Rc<ProbeSet>>,
    /// The next face to render: `probe * 6 + face`.
    pub next_layer: usize,
}

impl crate::TrRenderer {
    /// Renders the next [`FACES_PER_FRAME`] faces of the map's probes
    /// (placed first, at the map's first world view) if the back end wants
    /// them, before the world view of `tr.refdef` (`RE_RenderScene` has
    /// filled it in). The refdef is put back afterwards, and the views'
    /// draw surfaces are left behind the scene's.
    pub fn r_capture_probes(&mut self, com: &mut q3_common::common::Common) -> q3_common::error::Q3Result<()> {
        let size = self.backend.as_ref().map_or(0, |b| b.probe_face_size());
        if size == 0 || size as i32 > self.gl_config.vid_width.min(self.gl_config.vid_height) {
            return Ok(());
        }
        let Some(world) = self.tr.world.as_deref() else { return Ok(()) };
        if self.tr.probes.set.as_ref().is_none_or(|s| s.world != world.name || s.size != size) {
            let start = std::time::Instant::now();
            let set = place(world, &self.tr.shaders, size);
            q3_shared::com_printf!("reflection probes: {}, {:.2} seconds\n", set.probes.len(), start.elapsed().as_secs_f64());
            self.tr.probes = ProbeCapture { set: Some(Rc::new(set)), next_layer: 0 };
        }
        let Some(set) = self.tr.probes.set.clone() else { return Ok(()) };
        let total = set.probes.len() * 6;
        if self.tr.probes.next_layer >= total {
            return Ok(());
        }
        let saved = self.tr.refdef;
        let end = (self.tr.probes.next_layer + FACES_PER_FRAME).min(total);
        for layer in self.tr.probes.next_layer..end {
            let probe = &set.probes[layer / 6];
            let [f, l, u] = face_axes(layer % 6);
            let origin = Vec3::new(probe.origin[0], probe.origin[1], probe.origin[2]);
            let axis = [Vec3::new(f[0], f[1], f[2]), Vec3::new(l[0], l[1], l[2]), Vec3::new(u[0], u[1], u[2])];
            let rd = &mut self.tr.refdef;
            rd.x = 0;
            rd.y = 0;
            rd.width = size as i32;
            rd.height = size as i32;
            rd.fov_x = 90.0;
            rd.fov_y = 90.0;
            rd.vieworg = origin;
            rd.viewaxis = axis;
            rd.areamask = [0; crate::MAX_MAP_AREA_BYTES];
            rd.areamask_modified = true;
            // the world alone
            rd.first_entity = saved.first_entity;
            rd.num_entities = 0;
            rd.first_dlight = saved.first_dlight;
            rd.num_dlights = 0;
            rd.first_poly = saved.first_poly;
            rd.num_polys = 0;
            rd.probe_layer = Some(layer as u32);
            let mut parms = crate::ViewParms {
                viewport_x: 0,
                viewport_y: self.gl_config.vid_height - size as i32,
                viewport_width: size as i32,
                viewport_height: size as i32,
                is_portal: false,
                fov_x: 90.0,
                fov_y: 90.0,
                pvs_origin: origin,
                ..crate::ViewParms::default()
            };
            parms.ori.origin = origin;
            parms.ori.axis = axis;
            self.r_render_view(com, &parms)?;
        }
        self.tr.probes.next_layer = end;
        let drawn = self.tr.refdef.num_draw_surfs;
        self.tr.refdef = saved;
        self.tr.refdef.num_draw_surfs = drawn;
        self.tr.refdef.areamask_modified = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The direction a cube map is sampled with for texel (`u`, `v`)
    /// (-1..1, `v` down) of face `face`, by the cube map convention.
    fn cube_texel(face: usize, u: f32, v: f32) -> [f32; 3] {
        match face {
            0 => [1.0, -v, -u],
            1 => [-1.0, -v, u],
            2 => [u, 1.0, v],
            3 => [u, -1.0, -v],
            4 => [u, -v, 1.0],
            _ => [-u, -v, -1.0],
        }
    }

    /// Pixel (`x` right, `y` down, -1..1) of a 90-degree view along
    /// `axes` (forward, left, up) looks along forward - x left - y up;
    /// sampled with cube_dir, that must be the texel's direction.
    #[test]
    fn faces_match_the_cube_map_convention() {
        for face in 0..6 {
            let [f, l, up] = face_axes(face);
            for (x, y) in [(0.5f32, 0.25f32), (-0.7, 0.6), (0.1, -0.9)] {
                let world: [f32; 3] = std::array::from_fn(|i| f[i] - x * l[i] - y * up[i]);
                let sampled = cube_dir(world);
                let expected = cube_texel(face, x, y);
                for i in 0..3 {
                    assert!((sampled[i] - expected[i]).abs() < 1e-6, "face {face} at {x},{y}: {sampled:?} vs {expected:?}");
                }
            }
            // a right-handed view: forward x left = up
            let c = [f[1] * l[2] - f[2] * l[1], f[2] * l[0] - f[0] * l[2], f[0] * l[1] - f[1] * l[0]];
            assert_eq!(c, up, "face {face}");
        }
    }
}
