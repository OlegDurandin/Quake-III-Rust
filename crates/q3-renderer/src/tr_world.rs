//! Adding world and brush model surfaces to the view: PVS marking, BSP
//! traversal with frustum culling, dlight bits. Port of `tr_world.c`.
//! Group B.

use q3_client::refapi::{MAX_DLIGHTS, RDF_NOWORLDMODEL};
use q3_common::drop_error;
use q3_common::error::Q3Result;
use q3_shared::ENTITYNUM_WORLD;
use q3_shared::com_printf;
use q3_shared::math::{Vec3, clear_bounds};
use q3_shared::surfaceflags::CONTENTS_SOLID;

use crate::{
    CONTENTS_NODE, CULL_CLIP, CULL_IN, CULL_OUT, CullType, ModelData, QSORT_ENTITYNUM_SHIFT,
    SurfaceData, SurfaceRef, TrRenderer, World,
};

/// `R_ClusterPVS`: the PVS row of `cluster`, or `novis` (all visible) if
/// the world isn't vised or the cluster is out of range.
pub fn r_cluster_pvs(world: &World, cluster: i32) -> &[u8] {
    if let Some(vis) = &world.vis
        && cluster >= 0
        && cluster < world.num_clusters
    {
        let bytes = world.cluster_bytes.max(0) as usize;
        let start = cluster as usize * bytes;
        // not in C: a row past the end of the data counts as unvised
        if let Some(row) = vis.get(start..start + bytes) {
            return row;
        }
    }
    &world.novis
}

/// Bit `cluster` of a PVS row (missing bytes are visible, as `novis`).
fn pvs_bit(row: &[u8], cluster: i32) -> bool {
    row.get((cluster >> 3) as usize)
        .is_none_or(|b| b & (1 << (cluster & 7)) != 0)
}

/// `R_PointInLeaf`: the index of the leaf containing `p`.
pub fn r_point_in_leaf(world: &World, p: Vec3) -> usize {
    let mut node = 0;
    loop {
        let n = &world.nodes[node];
        if n.contents != CONTENTS_NODE {
            return node;
        }
        let plane = &world.planes[n.plane];
        let d = p.dot(plane.normal) - plane.dist;
        node = if d > 0.0 {
            n.children[0]
        } else {
            n.children[1]
        };
    }
}

impl TrRenderer {
    // -----------------------------------------------------------------
    // culling
    // -----------------------------------------------------------------

    /// `R_CullTriSurf`: true if the surface is completely culled away.
    fn r_cull_tri_surf(&self, bounds: &[Vec3; 2]) -> bool {
        self.r_cull_local_box(bounds) == CULL_OUT
    }

    /// `R_CullGrid`: true if the grid is completely culled away.
    fn r_cull_grid(
        &mut self,
        local_origin: Vec3,
        mesh_radius: f32,
        mesh_bounds: &[Vec3; 2],
    ) -> bool {
        if self.cvars.r_nocurves.integer() != 0 {
            return true;
        }

        let sphere_cull = if self.tr.current_entity_num != ENTITYNUM_WORLD {
            self.r_cull_local_point_and_radius(local_origin, mesh_radius)
        } else {
            self.r_cull_point_and_radius(local_origin, mesh_radius)
        };

        // check for trivial reject
        if sphere_cull == CULL_OUT {
            self.tr.pc.c_sphere_cull_patch_out += 1;
            return true;
        }
        if sphere_cull == CULL_CLIP {
            // check the bounding box
            self.tr.pc.c_sphere_cull_patch_clip += 1;
            let box_cull = self.r_cull_local_box(mesh_bounds);
            if box_cull == CULL_OUT {
                self.tr.pc.c_box_cull_patch_out += 1;
                return true;
            } else if box_cull == CULL_IN {
                self.tr.pc.c_box_cull_patch_in += 1;
            } else {
                self.tr.pc.c_box_cull_patch_clip += 1;
            }
        } else {
            self.tr.pc.c_sphere_cull_patch_in += 1;
        }
        false
    }

    /// `R_CullSurface`: tries to back face cull world surface `surf`
    /// before it is lit or added to the sorting list.
    fn r_cull_surface(&mut self, surf: usize) -> bool {
        if self.cvars.r_nocull.integer() != 0 {
            return false;
        }
        let world = self.world();
        let s = &world.surfaces[surf];
        match &s.data {
            SurfaceData::Grid(g) => {
                let (o, r, b) = (g.local_origin, g.mesh_radius, g.mesh_bounds);
                self.r_cull_grid(o, r, &b)
            }
            SurfaceData::Triangles(t) => self.r_cull_tri_surf(&t.bounds),
            SurfaceData::Face(f) => {
                let cull_type = self.tr.shaders[s.shader].cull_type;
                if cull_type == CullType::TwoSided {
                    return false;
                }
                // face culling
                if self.cvars.r_face_plane_cull.integer() == 0 {
                    return false;
                }
                let d = self.tr.ori.view_origin.dot(f.plane.normal);
                // don't cull exactly on the plane: rounding through the
                // BSP, ICD and hardware may cause pixel gaps otherwise
                if cull_type == CullType::FrontSided {
                    d < f.plane.dist - 8.0
                } else {
                    d > f.plane.dist + 8.0
                }
            }
            _ => false,
        }
    }

    // -----------------------------------------------------------------
    // dlights
    // -----------------------------------------------------------------

    /// `R_DlightSurface` (with `R_DlightFace`, `R_DlightGrid` and
    /// `R_DlightTrisurf`): narrows the dlights touching the leaf of world
    /// surface `surf` to those that may touch the surface, and stores them
    /// in it.
    fn r_dlight_surface(&mut self, surf: usize, dlight_bits: i32) -> i32 {
        let first = self.tr.refdef.first_dlight;
        let num = self.tr.refdef.num_dlights;
        let dlights = &self.back_end_data.dlights[first..first + num];
        let world = self.tr.world.as_deref_mut().expect("no world loaded");
        let mut bits = dlight_bits;
        let mut culled = false;
        match &mut world.surfaces[surf].data {
            SurfaceData::Face(face) => {
                for (i, dl) in dlights.iter().enumerate() {
                    if bits & (1 << i) == 0 {
                        continue;
                    }
                    let d = dl.origin.dot(face.plane.normal) - face.plane.dist;
                    if d < -dl.radius || d > dl.radius {
                        // dlight doesn't reach the plane
                        bits &= !(1 << i);
                    }
                }
                culled = bits == 0;
                face.dlight_bits = bits;
            }
            SurfaceData::Grid(grid) => {
                let b = &grid.mesh_bounds;
                for (i, dl) in dlights.iter().enumerate() {
                    if bits & (1 << i) == 0 {
                        continue;
                    }
                    let o = dl.origin;
                    let r = dl.radius;
                    if o[0] - r > b[1][0]
                        || o[0] + r < b[0][0]
                        || o[1] - r > b[1][1]
                        || o[1] + r < b[0][1]
                        || o[2] - r > b[1][2]
                        || o[2] + r < b[0][2]
                    {
                        // dlight doesn't reach the bounds
                        bits &= !(1 << i);
                    }
                }
                culled = bits == 0;
                grid.dlight_bits = bits;
            }
            SurfaceData::Triangles(tri) => {
                // FIXME (C): more dlight culling to trisurfs
                tri.dlight_bits = bits;
            }
            _ => bits = 0,
        }
        if culled {
            self.tr.pc.c_dlight_surfaces_culled += 1;
        }
        if bits != 0 {
            self.tr.pc.c_dlight_surfaces += 1;
        }
        bits
    }

    /// `R_AddWorldSurface`.
    fn r_add_world_surface(&mut self, surf: usize, dlight_bits: i32) {
        let view_count = self.tr.view_count;
        let (shader, fog_index) = {
            let world = self.tr.world.as_deref_mut().expect("no world loaded");
            let s = &mut world.surfaces[surf];
            if s.view_count == view_count {
                return; // already in this view
            }
            s.view_count = view_count;
            (s.shader, s.fog_index)
        };

        // try to cull before dlighting or adding
        if self.r_cull_surface(surf) {
            return;
        }

        // check for dlighting
        let mut dlight_bits = dlight_bits;
        if dlight_bits != 0 {
            dlight_bits = self.r_dlight_surface(surf, dlight_bits);
            dlight_bits = (dlight_bits != 0) as i32;
        }

        self.r_add_draw_surf(
            SurfaceRef::World(surf as u32),
            shader,
            fog_index,
            dlight_bits,
        );
    }

    // -----------------------------------------------------------------
    // brush models
    // -----------------------------------------------------------------

    /// `R_AddBrushModelSurfaces`: the surfaces of the brush model of scene
    /// entity `ent` (an index into `back_end_data.entities`; it is
    /// `tr.current_entity`).
    ///
    /// ioq3 fix: the entity's lighting is set up too
    /// (`R_SetupEntityLighting`), for brush models with
    /// `rgbGen lightingDiffuse` shaders.
    pub fn r_add_brush_model_surfaces(&mut self, ent: usize) {
        let h_model = self.back_end_data.entities[ent].e.h_model;
        let ModelData::Brush(bmodel) = self.r_get_model_by_handle(h_model).data else {
            return;
        };
        let Some(bm) = self
            .tr
            .world
            .as_deref()
            .and_then(|w| w.bmodels.get(bmodel))
            .copied()
        else {
            return;
        };

        if self.r_cull_local_box(&bm.bounds) == CULL_OUT {
            return;
        }

        self.r_setup_entity_lighting(ent);
        self.r_dlight_bmodel(bmodel);

        let need_dlights = self.entity(self.tr.current_entity).need_dlights as i32;
        for i in 0..bm.num_surfaces {
            self.r_add_world_surface(bm.first_surface + i, need_dlights);
        }
    }

    // -----------------------------------------------------------------
    // the world model
    // -----------------------------------------------------------------

    /// `R_RecursiveWorldNode`. ioq3 fix: plane and dlight bits are
    /// unsigned (32 dlights).
    #[allow(clippy::needless_range_loop)] // frustum planes as in C
    fn r_recursive_world_node(&mut self, node: usize, plane_bits: u32, dlight_bits: u32) {
        let mut node = node;
        let mut plane_bits = plane_bits;
        let mut dlight_bits = dlight_bits;
        let nocull = self.cvars.r_nocull.integer() != 0;

        loop {
            let n = self.world().nodes[node];

            // if the node wasn't marked as potentially visible, exit
            if n.visframe != self.tr.vis_count {
                return;
            }

            // if the bounding volume is outside the frustum, nothing
            // inside can be visible
            if !nocull {
                for i in 0..4 {
                    if plane_bits & (1 << i) != 0 {
                        let r = self.tr.view_parms.frustum[i].box_on_side(n.mins, n.maxs);
                        if r == 2 {
                            return; // culled
                        }
                        if r == 1 {
                            // all descendants will also be in front
                            plane_bits &= !(1 << i);
                        }
                    }
                }
            }

            if n.contents != CONTENTS_NODE {
                break;
            }

            // a decision point: go down both sides (front first; sort
            // order doesn't matter)

            // determine which dlights are needed
            let mut new_dlights = [0u32; 2];
            if dlight_bits != 0 {
                let plane = self.world().planes[n.plane];
                let first = self.tr.refdef.first_dlight;
                let num = self.tr.refdef.num_dlights;
                for (i, dl) in self.back_end_data.dlights[first..first + num]
                    .iter()
                    .enumerate()
                {
                    if dlight_bits & (1 << i) != 0 {
                        let dist = dl.origin.dot(plane.normal) - plane.dist;
                        if dist > -dl.radius {
                            new_dlights[0] |= 1 << i;
                        }
                        if dist < dl.radius {
                            new_dlights[1] |= 1 << i;
                        }
                    }
                }
            }

            // recurse down the children, front side first
            self.r_recursive_world_node(n.children[0], plane_bits, new_dlights[0]);

            // tail recurse
            node = n.children[1];
            dlight_bits = new_dlights[1];
        }

        // leaf node, so add mark surfaces
        self.tr.pc.c_leafs += 1;
        let n = self.world().nodes[node];

        // add to z buffer bounds
        let vb = &mut self.tr.view_parms.vis_bounds;
        for i in 0..3 {
            if n.mins[i] < vb[0][i] {
                vb[0][i] = n.mins[i];
            }
            if n.maxs[i] > vb[1][i] {
                vb[1][i] = n.maxs[i];
            }
        }

        // add the individual surfaces (one may have already been added if
        // it spans multiple leafs)
        for m in n.first_mark_surface..n.first_mark_surface + n.num_mark_surfaces {
            let surf = self.world().mark_surfaces[m];
            self.r_add_world_surface(surf, dlight_bits as i32);
        }
    }

    /// `R_inPVS`. C reads the collision model's PVS (`CM_ClusterPVS`); the
    /// renderer's own world vis is the same data. False without a world.
    pub fn r_in_pvs(&self, p1: Vec3, p2: Vec3) -> bool {
        let Some(world) = self.tr.world.as_deref() else {
            return false;
        };
        let leaf = r_point_in_leaf(world, p1);
        let vis = r_cluster_pvs(world, world.nodes[leaf].cluster);
        let leaf = r_point_in_leaf(world, p2);
        pvs_bit(vis, world.nodes[leaf].cluster)
    }

    /// `R_MarkLeaves`: marks the leaves and nodes that are in the PVS of
    /// the current cluster.
    fn r_mark_leaves(&mut self) -> Q3Result<()> {
        // lockpvs lets designers walk around to determine the extent of
        // the current pvs
        if self.cvars.r_lockpvs.integer() != 0 {
            return Ok(());
        }

        let Some(world) = self.tr.world.as_deref() else {
            drop_error!("R_PointInLeaf: bad model");
        };

        // current viewcluster
        let leaf = r_point_in_leaf(world, self.tr.view_parms.pvs_origin);
        let cluster = world.nodes[leaf].cluster;
        let area = world.nodes[leaf].area;

        // if the cluster is the same and the area visibility matrix hasn't
        // changed, we don't need to mark everything again; if r_showcluster
        // was just turned on, remark everything
        let showcluster = &self.cvars.r_showcluster;
        if self.tr.view_cluster == cluster
            && !self.tr.refdef.areamask_modified
            && !showcluster.modified()
        {
            return Ok(());
        }

        if showcluster.modified() || showcluster.integer() != 0 {
            showcluster.set_modified(false);
            if showcluster.integer() != 0 {
                com_printf!("cluster:{cluster}  area:{area}\n");
            }
        }

        self.tr.vis_count += 1;
        self.tr.view_cluster = cluster;
        let vis_count = self.tr.vis_count;
        let novis = self.cvars.r_novis.integer() != 0;
        let areamask = self.tr.refdef.areamask;

        let world = self.tr.world.as_deref_mut().expect("world");
        if novis || cluster == -1 {
            for n in world.nodes.iter_mut() {
                if n.contents != CONTENTS_SOLID {
                    n.visframe = vis_count;
                }
            }
            return Ok(());
        }

        let vis = r_cluster_pvs(world, cluster).to_vec();
        for i in 0..world.nodes.len() {
            let leaf = &world.nodes[i];
            let cluster = leaf.cluster;
            if cluster < 0 || cluster >= world.num_clusters {
                continue;
            }
            // check general pvs
            if !pvs_bit(&vis, cluster) {
                continue;
            }
            // check for door connection (an area out of the mask's range
            // isn't masked)
            let area = leaf.area;
            if area >= 0
                && areamask
                    .get((area >> 3) as usize)
                    .is_some_and(|b| b & (1 << (area & 7)) != 0)
            {
                continue; // not visible
            }

            let mut parent = Some(i);
            while let Some(p) = parent {
                if world.nodes[p].visframe == vis_count {
                    break;
                }
                world.nodes[p].visframe = vis_count;
                parent = world.nodes[p].parent;
            }
        }
        Ok(())
    }

    /// `R_AddWorldSurfaces`: marks the leaves visible from the view
    /// cluster (`R_MarkLeaves`) and adds the world's surfaces.
    ///
    /// ioq3 fix: the dlight mask is computed in 64 bits, so 32 dlights
    /// don't overflow `1 << 32`.
    pub fn r_add_world_surfaces(&mut self) -> Q3Result<()> {
        if self.cvars.r_drawworld.integer() == 0 {
            return Ok(());
        }
        if self.tr.refdef.rdflags & RDF_NOWORLDMODEL != 0 {
            return Ok(());
        }

        self.tr.current_entity_num = ENTITYNUM_WORLD;
        self.tr.shifted_entity_num = (self.tr.current_entity_num as u32) << QSORT_ENTITYNUM_SHIFT;

        // determine which leaves are in the PVS / areamask
        self.r_mark_leaves()?;

        // clear out the visible min/max
        let (mins, maxs) = clear_bounds();
        self.tr.view_parms.vis_bounds = [mins, maxs];

        // perform frustum culling and add all the potentially visible
        // surfaces
        if self.tr.refdef.num_dlights > MAX_DLIGHTS {
            self.tr.refdef.num_dlights = MAX_DLIGHTS;
        }
        let dlight_bits = ((1u64 << self.tr.refdef.num_dlights) - 1) as u32;
        self.r_recursive_world_node(0, 15, dlight_bits);
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::tr_bsp::tests::load_q3dm17;

    /// A [`GlWindow`](crate::GlWindow) for tests that never touch GL.
    pub(crate) struct NoWindow;

    impl crate::GlWindow for NoWindow {
        fn set_mode(
            &mut self,
            _mode: crate::glimp::VideoMode,
        ) -> Option<crate::glimp::ContextInfo> {
            None
        }
        fn drawable_size(&self) -> (i32, i32) {
            (0, 0)
        }
        fn get_proc_address(&self, _name: &str) -> *const std::ffi::c_void {
            std::ptr::null()
        }
        fn swap_buffers(&mut self) {}
        fn shutdown(&mut self, _destroy_window: bool) {}
    }

    #[test]
    fn pvs_and_leaves() {
        let Some((w, _)) = load_q3dm17() else {
            return;
        };
        // a point in the open: the middle of the map's bounds isn't
        // necessarily open, so take the center of a leaf with a cluster
        let leaf_index = (w.num_decision_nodes..w.nodes.len())
            .find(|&i| w.nodes[i].cluster >= 0 && w.nodes[i].num_mark_surfaces > 0)
            .expect("a leaf");
        let leaf = w.nodes[leaf_index];
        let p = (leaf.mins + leaf.maxs) * 0.5;
        let found = r_point_in_leaf(&w, p);
        assert!(found >= w.num_decision_nodes);
        // the point is inside the found leaf's box
        let f = w.nodes[found];
        for i in 0..3 {
            assert!(p[i] >= f.mins[i] && p[i] <= f.maxs[i]);
        }
        // a cluster sees itself
        let row = r_cluster_pvs(&w, f.cluster);
        assert!(pvs_bit(row, f.cluster));
        assert_eq!(r_cluster_pvs(&w, -1), &w.novis[..]);

        let mut r = TrRenderer::new(Box::new(NoWindow));
        r.tr.world = Some(Box::new(w));
        assert!(r.r_in_pvs(p, p));

        // mark the leaves from that point and count what's visible
        r.tr.view_parms.pvs_origin = p;
        r.tr.view_cluster = -2;
        r.r_mark_leaves().unwrap();
        let w = r.world();
        let vis_count = r.tr.vis_count;
        assert_eq!(w.nodes[0].visframe, vis_count, "the root is marked");
        assert_eq!(w.nodes[found].visframe, vis_count);
        let marked = w.nodes.iter().filter(|n| n.visframe == vis_count).count();
        assert!(marked > 1 && marked < w.nodes.len(), "{marked}");
        // every marked node's parent is marked
        for n in w.nodes.iter().filter(|n| n.visframe == vis_count) {
            if let Some(p) = n.parent {
                assert_eq!(w.nodes[p].visframe, vis_count);
            }
        }
        // the same cluster again: nothing changes
        r.r_mark_leaves().unwrap();
        assert_eq!(r.tr.vis_count, vis_count);
    }

    #[test]
    fn world_walk() {
        let Some((w, _)) = load_q3dm17() else {
            return;
        };
        let leaf = (w.num_decision_nodes..w.nodes.len())
            .map(|i| w.nodes[i])
            .find(|n| n.cluster >= 0 && n.num_mark_surfaces > 0)
            .expect("a leaf");
        let p = (leaf.mins + leaf.maxs) * 0.5;
        let max_shader = w.surfaces.iter().map(|s| s.shader).max().unwrap();

        let mut r = TrRenderer::new(Box::new(NoWindow));
        r.back_end_data = crate::BackEndData::new(1, 1);
        r.tr.shaders = vec![crate::Shader::default(); max_shader + 1];
        r.tr.world = Some(Box::new(w));
        r.tr.view_count = 1;
        r.tr.view_cluster = -2;
        r.tr.view_parms.pvs_origin = p;
        r.tr.ori.view_origin = p;
        r.tr.ori.axis = q3_shared::math::AXIS_DEFAULT;
        r.tr.view_parms.ori = r.tr.ori;

        // a frustum that contains everything
        let wide = |n: Vec3| q3_shared::math::Plane::new(n, -1e6);
        r.tr.view_parms.frustum = [
            wide(Vec3::new(1.0, 0.0, 0.0)),
            wide(Vec3::new(-1.0, 0.0, 0.0)),
            wide(Vec3::new(0.0, 1.0, 0.0)),
            wide(Vec3::new(0.0, -1.0, 0.0)),
        ];
        r.r_add_world_surfaces().unwrap();
        let all = r.tr.refdef.num_draw_surfs;
        assert!(all > 10, "{all} surfaces");
        assert!(r.tr.pc.c_leafs > 0);
        let vb = r.tr.view_parms.vis_bounds;
        for i in 0..3 {
            assert!(vb[0][i] <= p[i] && vb[1][i] >= p[i]);
        }
        // every added surface is a distinct world surface
        let mut seen = std::collections::HashSet::new();
        for ds in &r.back_end_data.draw_surfs[..all] {
            let SurfaceRef::World(s) = ds.surface else {
                panic!("{:?}", ds.surface);
            };
            assert!(seen.insert(s));
            assert_eq!(
                ds.sort >> QSORT_ENTITYNUM_SHIFT & 0x3ff,
                ENTITYNUM_WORLD as u32
            );
        }

        // a frustum plane facing away from everything: nothing is added
        r.tr.view_count += 1;
        r.tr.refdef.num_draw_surfs = 0;
        r.tr.view_parms.frustum[0] = q3_shared::math::Plane::new(Vec3::new(1.0, 0.0, 0.0), 1e6);
        r.r_add_world_surfaces().unwrap();
        assert_eq!(r.tr.refdef.num_draw_surfs, 0);
    }
}
