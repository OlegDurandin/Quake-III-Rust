//! Port of q3map/portals.c: portalization of the tree, entity flood fill
//! (leak detection), outside filling and area flooding.
//!
//! Portals live in [`Tree::portals`]; `AllocPortal`/`FreePortal` are a push
//! and dropping the tree (the never-printed `c_active_portals` /
//! `c_peak_portals` counters are dropped).

use super::brush::winding_is_tiny;
use super::fp::dot;
use super::winding::{base_winding_for_plane, chop_opt, chop_winding_in_place, clip_winding_epsilon};
use super::{Bsp, CLIP_EPSILON, PLANENUM_LEAF, Plane, Portal, Tree};
use crate::cmdlib::{Error, Result};
use crate::mathlib::{Vec3, add_point_to_bounds, clear_bounds, vector_compare};
use crate::polylib::{MAX_WORLD_COORD, MIN_WORLD_COORD, ON_EPSILON, Winding};
use crate::{bail, printf, qprintf};

/// `SIDESPACE`: padding of the head node portals.
const SIDESPACE: i32 = 8;
/// `BASE_WINDING_EPSILON`.
const BASE_WINDING_EPSILON: f32 = 0.001;
/// `SPLIT_WINDING_EPSILON`.
const SPLIT_WINDING_EPSILON: f32 = 0.001;

/// The counters of portals.c.
#[derive(Debug, Clone, Default)]
pub struct PortalStats {
    pub c_tinyportals: i32,
    pub c_floodedleafs: i32,
    pub c_areas: i32,
    pub c_outside: i32,
    pub c_inside: i32,
    pub c_solid: i32,
}

/// `-vec` as C's `VectorSubtract(vec3_origin, v, out)` (keeps `0 - 0 = +0`).
fn negate(v: Vec3) -> Vec3 {
    Vec3([0.0 - v[0], 0.0 - v[1], 0.0 - v[2]])
}

impl Tree {
    /// `AllocPortal`.
    fn alloc_portal(&mut self, p: Portal) -> usize {
        self.portals.push(p);
        self.portals.len() - 1
    }

    /// `AddPortalToNodes`.
    pub fn add_portal_to_nodes(&mut self, p: usize, front: usize, back: usize) -> Result<()> {
        if self.portals[p].nodes[0].is_some() || self.portals[p].nodes[1].is_some() {
            bail!("AddPortalToNode: allready included");
        }
        self.portals[p].nodes[0] = Some(front);
        self.portals[p].next[0] = self.nodes[front].portals;
        self.nodes[front].portals = Some(p);

        self.portals[p].nodes[1] = Some(back);
        self.portals[p].next[1] = self.nodes[back].portals;
        self.nodes[back].portals = Some(p);
        Ok(())
    }

    /// `RemovePortalFromNode`.
    pub fn remove_portal_from_node(&mut self, portal: usize, l: usize) -> Result<()> {
        // remove reference to the current portal; `pp` is either the leaf's
        // list head (None) or `next[side]` of portal t
        let mut pp: Option<(usize, usize)> = None;
        loop {
            let t = match pp {
                None => self.nodes[l].portals,
                Some((t, s)) => self.portals[t].next[s],
            };
            let Some(t) = t else {
                bail!("RemovePortalFromNode: portal not in leaf");
            };
            if t == portal {
                break;
            }
            if self.portals[t].nodes[0] == Some(l) {
                pp = Some((t, 0));
            } else if self.portals[t].nodes[1] == Some(l) {
                pp = Some((t, 1));
            } else {
                bail!("RemovePortalFromNode: portal not bounding leaf");
            }
        }
        let side = if self.portals[portal].nodes[0] == Some(l) {
            0
        } else if self.portals[portal].nodes[1] == Some(l) {
            1
        } else {
            return Ok(());
        };
        let next = self.portals[portal].next[side];
        match pp {
            None => self.nodes[l].portals = next,
            Some((t, s)) => self.portals[t].next[s] = next,
        }
        self.portals[portal].nodes[side] = None;
        Ok(())
    }

    /// The portals of node `n` with the side `n` is on (`s = (p->nodes[1]
    /// == node)`), in list order.
    pub fn node_portals(&self, n: usize) -> Vec<(usize, usize)> {
        let mut out = Vec::new();
        let mut p = self.nodes[n].portals;
        while let Some(pi) = p {
            let s = usize::from(self.portals[pi].nodes[1] == Some(n));
            out.push((pi, s));
            p = self.portals[pi].next[s];
        }
        out
    }

    /// `Portal_Passable`: `true` if the portal has non-opaque leafs on both
    /// sides.
    pub fn portal_passable(&self, p: usize) -> Result<bool> {
        let p = &self.portals[p];
        if p.onnode.is_none() {
            return Ok(false); // to global outsideleaf
        }
        let (n0, n1) = (p.nodes[0].unwrap(), p.nodes[1].unwrap());
        if self.nodes[n0].planenum != PLANENUM_LEAF || self.nodes[n1].planenum != PLANENUM_LEAF {
            bail!("Portal_EntityFlood: not a leaf");
        }
        Ok(!self.nodes[n0].opaque && !self.nodes[n1].opaque)
    }
}

impl Bsp {
    /// `MakeHeadnodePortals`: the portals facing the outside node.
    fn make_headnode_portals(&mut self, tree: &mut Tree) -> Result<()> {
        let node = tree.headnode;
        // pad with some space so there will never be null volume leafs
        let mut bounds = [Vec3::ZERO; 2];
        for i in 0..3 {
            bounds[0][i] = tree.mins[i] - SIDESPACE as f32;
            bounds[1][i] = tree.maxs[i] + SIDESPACE as f32;
            if bounds[0][i] >= bounds[1][i] {
                bail!("Backwards tree volume");
            }
        }
        let out = tree.outside_node;
        tree.nodes[out].planenum = PLANENUM_LEAF;
        tree.nodes[out].brushlist = Default::default();
        tree.nodes[out].portals = None;
        tree.nodes[out].opaque = false;

        let mut portals = [0usize; 6];
        let mut bplanes = [Plane::default(); 6];
        for i in 0..3 {
            for j in 0..2 {
                let n = j * 3 + i;
                let mut pl = Plane::default();
                if j == 1 {
                    pl.normal[i] = -1.0;
                    pl.dist = -bounds[j][i];
                } else {
                    pl.normal[i] = 1.0;
                    pl.dist = bounds[j][i];
                }
                bplanes[n] = pl;
                let w = base_winding_for_plane(pl.normal, pl.dist)?;
                let p = tree.alloc_portal(Portal {
                    plane: pl,
                    winding: Some(w),
                    ..Default::default()
                });
                portals[n] = p;
                tree.add_portal_to_nodes(p, node, out)?;
            }
        }
        // clip the basewindings by all the other planes
        for i in 0..6 {
            for j in 0..6 {
                if j == i {
                    continue;
                }
                let w = tree.portals[portals[i]].winding.take();
                let w = w.ok_or_else(|| Error::new("MakeHeadnodePortals: NULL winding"))?;
                tree.portals[portals[i]].winding =
                    chop_winding_in_place(w, bplanes[j].normal, bplanes[j].dist, ON_EPSILON as f32)?;
            }
        }
        Ok(())
    }

    /// `BaseWindingForNode`: the node plane's winding clipped by all the
    /// parents.
    fn base_winding_for_node(&self, tree: &Tree, mut node: usize) -> Result<Option<Winding>> {
        let plane = &self.planes[tree.nodes[node].planenum as usize];
        let mut w = Some(base_winding_for_plane(plane.normal, plane.dist)?);
        // clip by all the parents
        let mut n = tree.nodes[node].parent;
        while let Some(ni) = n {
            if w.is_none() {
                break;
            }
            let plane = &self.planes[tree.nodes[ni].planenum as usize];
            if tree.nodes[ni].children[0] == node {
                // take front
                w = chop_opt(w, plane.normal, plane.dist, BASE_WINDING_EPSILON)?;
            } else {
                // take back
                w = chop_opt(w, negate(plane.normal), -plane.dist, BASE_WINDING_EPSILON)?;
            }
            node = ni;
            n = tree.nodes[ni].parent;
        }
        Ok(w)
    }

    /// `MakeNodePortal`: the node plane's winding clipped by the parents
    /// and the node's portals becomes a portal between its children.
    fn make_node_portal(&mut self, tree: &mut Tree, node: usize) -> Result<()> {
        let mut w = self.base_winding_for_node(tree, node)?;
        // clip the portal by all the other portals in the node
        let mut p = tree.nodes[node].portals;
        while let Some(pi) = p {
            if w.is_none() {
                break;
            }
            let portal = &tree.portals[pi];
            let (side, normal, dist) = if portal.nodes[0] == Some(node) {
                (0, portal.plane.normal, portal.plane.dist)
            } else if portal.nodes[1] == Some(node) {
                (1, negate(portal.plane.normal), -portal.plane.dist)
            } else {
                bail!("CutNodePortals_r: mislinked portal");
            };
            w = chop_opt(w, normal, dist, CLIP_EPSILON as f32)?;
            p = tree.portals[pi].next[side];
        }
        let Some(w) = w else { return Ok(()) };
        if winding_is_tiny(&w) {
            self.portal_stats.c_tinyportals += 1;
            return Ok(());
        }
        let n = &tree.nodes[node];
        let new_portal = tree.alloc_portal(Portal {
            plane: self.planes[n.planenum as usize],
            onnode: Some(node),
            winding: Some(w),
            hint: n.hint,
            ..Default::default()
        });
        let [c0, c1] = tree.nodes[node].children;
        tree.add_portal_to_nodes(new_portal, c0, c1)
    }

    /// `SplitNodePortals`: moves or splits the portals that bound `node`
    /// so that its children have them instead.
    fn split_node_portals(&mut self, tree: &mut Tree, node: usize) -> Result<()> {
        let plane = self.planes[tree.nodes[node].planenum as usize];
        let [f, b] = tree.nodes[node].children;

        let mut p = tree.nodes[node].portals;
        while let Some(pi) = p {
            let side = if tree.portals[pi].nodes[0] == Some(node) {
                0
            } else if tree.portals[pi].nodes[1] == Some(node) {
                1
            } else {
                bail!("SplitNodePortals: mislinked portal");
            };
            let next_portal = tree.portals[pi].next[side];
            let other_node = tree.portals[pi].nodes[1 - side].unwrap();
            let (n0, n1) = (tree.portals[pi].nodes[0].unwrap(), tree.portals[pi].nodes[1].unwrap());
            tree.remove_portal_from_node(pi, n0)?;
            tree.remove_portal_from_node(pi, n1)?;

            // cut the portal into two portals, one on each side of the cut plane
            let (mut frontwinding, mut backwinding) = {
                let w = tree.portals[pi].winding.as_ref().ok_or_else(|| Error::new("SplitNodePortals: NULL winding"))?;
                clip_winding_epsilon(w, plane.normal, plane.dist, SPLIT_WINDING_EPSILON)?
            };

            if frontwinding.as_ref().is_some_and(winding_is_tiny) {
                let p0 = frontwinding.as_ref().unwrap().p[0];
                if tree.nodes[f].tinyportals == 0 {
                    tree.nodes[f].referencepoint = p0;
                }
                tree.nodes[f].tinyportals += 1;
                if tree.nodes[other_node].tinyportals == 0 {
                    tree.nodes[other_node].referencepoint = p0;
                }
                tree.nodes[other_node].tinyportals += 1;
                frontwinding = None;
                self.portal_stats.c_tinyportals += 1;
            }
            if backwinding.as_ref().is_some_and(winding_is_tiny) {
                let p0 = backwinding.as_ref().unwrap().p[0];
                if tree.nodes[b].tinyportals == 0 {
                    tree.nodes[b].referencepoint = p0;
                }
                tree.nodes[b].tinyportals += 1;
                if tree.nodes[other_node].tinyportals == 0 {
                    tree.nodes[other_node].referencepoint = p0;
                }
                tree.nodes[other_node].tinyportals += 1;
                backwinding = None;
                self.portal_stats.c_tinyportals += 1;
            }

            match (frontwinding, backwinding) {
                (None, None) => {
                    // tiny windings on both sides
                }
                (None, Some(_)) => {
                    // the portal keeps its whole winding
                    if side == 0 {
                        tree.add_portal_to_nodes(pi, b, other_node)?;
                    } else {
                        tree.add_portal_to_nodes(pi, other_node, b)?;
                    }
                }
                (Some(_), None) => {
                    if side == 0 {
                        tree.add_portal_to_nodes(pi, f, other_node)?;
                    } else {
                        tree.add_portal_to_nodes(pi, other_node, f)?;
                    }
                }
                (Some(fw), Some(bw)) => {
                    // the winding is split
                    let mut np = tree.portals[pi].clone();
                    np.winding = Some(bw);
                    let new_portal = tree.alloc_portal(np);
                    tree.portals[pi].winding = Some(fw);
                    if side == 0 {
                        tree.add_portal_to_nodes(pi, f, other_node)?;
                        tree.add_portal_to_nodes(new_portal, b, other_node)?;
                    } else {
                        tree.add_portal_to_nodes(pi, other_node, f)?;
                        tree.add_portal_to_nodes(new_portal, other_node, b)?;
                    }
                }
            }
            p = next_portal;
        }
        tree.nodes[node].portals = None;
        Ok(())
    }

    /// `CalcNodeBounds`: mins/maxs of the node's portals.
    fn calc_node_bounds(tree: &mut Tree, node: usize) {
        let (mut mins, mut maxs) = clear_bounds();
        for (p, _) in tree.node_portals(node) {
            if let Some(w) = &tree.portals[p].winding {
                for pt in &w.p {
                    add_point_to_bounds(*pt, &mut mins, &mut maxs);
                }
            }
        }
        tree.nodes[node].mins = mins;
        tree.nodes[node].maxs = maxs;
    }

    /// `MakeTreePortals_r`.
    fn make_tree_portals_r(&mut self, tree: &mut Tree, node: usize) -> Result<()> {
        Self::calc_node_bounds(tree, node);
        let n = &tree.nodes[node];
        if n.mins[0] >= n.maxs[0] {
            printf!("WARNING: node without a volume\n");
            printf!("node has {} tiny portals\n", n.tinyportals);
            printf!(
                "node reference point {:1.2} {:1.2} {:1.2}\n",
                n.referencepoint[0],
                n.referencepoint[1],
                n.referencepoint[2]
            );
        }
        for i in 0..3 {
            if n.mins[i] < MIN_WORLD_COORD as f32 || n.maxs[i] > MAX_WORLD_COORD as f32 {
                printf!("WARNING: node with unbounded volume\n");
                break;
            }
        }
        if n.planenum == PLANENUM_LEAF {
            return Ok(());
        }
        self.make_node_portal(tree, node)?;
        self.split_node_portals(tree, node)?;
        let [c0, c1] = tree.nodes[node].children;
        self.make_tree_portals_r(tree, c0)?;
        self.make_tree_portals_r(tree, c1)
    }

    /// `MakeTreePortals`.
    pub fn make_tree_portals(&mut self, tree: &mut Tree) -> Result<()> {
        qprintf!("----- MakeTreePortals -----\n");
        self.make_headnode_portals(tree)?;
        self.make_tree_portals_r(tree, tree.headnode)?;
        qprintf!("{:6} tiny portals\n", self.portal_stats.c_tinyportals);
        Ok(())
    }

    // ------------------------------------------------------------------
    // FLOOD ENTITIES

    /// `FloodPortals_r`.
    fn flood_portals_r(&mut self, tree: &mut Tree, node: usize, dist: i32) {
        let n = &tree.nodes[node];
        if n.occupied != 0 || n.opaque {
            return;
        }
        self.portal_stats.c_floodedleafs += 1;
        tree.nodes[node].occupied = dist;
        for (p, s) in tree.node_portals(node) {
            let other = tree.portals[p].nodes[1 - s].unwrap();
            self.flood_portals_r(tree, other, dist + 1);
        }
    }

    /// `PlaceOccupant`.
    fn place_occupant(&mut self, tree: &mut Tree, origin: Vec3, occupant: usize) -> bool {
        // find the leaf to start in
        let mut node = tree.headnode;
        while tree.nodes[node].planenum != PLANENUM_LEAF {
            let plane = &self.planes[tree.nodes[node].planenum as usize];
            let d = dot(origin, plane.normal) - plane.dist;
            node = if d >= 0.0 { tree.nodes[node].children[0] } else { tree.nodes[node].children[1] };
        }
        if tree.nodes[node].opaque {
            return false;
        }
        tree.nodes[node].occupant = Some(occupant);
        self.flood_portals_r(tree, node, 1);
        true
    }

    /// `FloodEntities`: marks all nodes that can be reached by entities;
    /// `true` if the map is sealed.
    pub fn flood_entities(&mut self, tree: &mut Tree) -> bool {
        qprintf!("--- FloodEntities ---\n");
        let mut inside = false;
        tree.nodes[tree.outside_node].occupied = 0;
        self.portal_stats.c_floodedleafs = 0;
        for i in 1..self.entities.len() {
            let mut origin = self.entities[i].ent.vector_for_key("origin");
            if vector_compare(origin, Vec3::ZERO) {
                continue;
            }
            origin[2] += 1.0; // so objects on floor are ok
            if self.place_occupant(tree, origin, i) {
                inside = true;
            }
        }
        qprintf!("{:5} flooded leafs\n", self.portal_stats.c_floodedleafs);
        let outside = tree.nodes[tree.outside_node].occupied != 0;
        if !inside {
            qprintf!("no entities in open -- no filling\n");
        } else if outside {
            qprintf!("entity reached from outside -- no filling\n");
        }
        inside && !outside
    }

    // ------------------------------------------------------------------
    // FLOOD AREAS

    /// `FloodAreas_r`.
    fn flood_areas_r(&mut self, tree: &mut Tree, node: usize) -> Result<()> {
        let c_areas = self.portal_stats.c_areas;
        if tree.nodes[node].areaportal {
            if tree.nodes[node].area == -1 {
                tree.nodes[node].area = c_areas;
            }
            // this node is part of an area portal brush
            let Some(head) = tree.nodes[node].brushlist.head() else {
                bail!("FloodAreas_r: areaportal leaf without brushes");
            };
            let b = &mut self.brushes[head.original];
            // if the current area has allready touched this
            // portal, we are done
            if b.portalareas[0] == c_areas || b.portalareas[1] == c_areas {
                return Ok(());
            }
            // note the current area as bounding the portal
            if b.portalareas[1] != -1 {
                printf!("WARNING: areaportal brush {} touches > 2 areas\n", b.brushnum);
                return Ok(());
            }
            if b.portalareas[0] != -1 {
                b.portalareas[1] = c_areas;
            } else {
                b.portalareas[0] = c_areas;
            }
            return Ok(());
        }
        if tree.nodes[node].area != -1 {
            return Ok(()); // allready got it
        }
        if tree.nodes[node].cluster == -1 {
            return Ok(());
        }
        tree.nodes[node].area = c_areas;
        for (p, s) in tree.node_portals(node) {
            if !tree.portal_passable(p)? {
                continue;
            }
            let other = tree.portals[p].nodes[1 - s].unwrap();
            self.flood_areas_r(tree, other)?;
        }
        Ok(())
    }

    /// `FindAreas_r`: floods from every leaf that has no area yet.
    fn find_areas_r(&mut self, tree: &mut Tree, node: usize) -> Result<()> {
        if tree.nodes[node].planenum != PLANENUM_LEAF {
            let [c0, c1] = tree.nodes[node].children;
            self.find_areas_r(tree, c0)?;
            return self.find_areas_r(tree, c1);
        }
        let n = &tree.nodes[node];
        if n.opaque || n.areaportal || n.area != -1 {
            return Ok(());
        }
        self.flood_areas_r(tree, node)?;
        self.portal_stats.c_areas += 1;
        Ok(())
    }

    /// `CheckAreas_r`.
    fn check_areas_r(&self, tree: &Tree, node: usize) {
        let n = &tree.nodes[node];
        if n.planenum != PLANENUM_LEAF {
            self.check_areas_r(tree, n.children[0]);
            self.check_areas_r(tree, n.children[1]);
            return;
        }
        if n.opaque {
            return;
        }
        if n.cluster != -1 && n.area == -1 {
            printf!("WARNING: cluster {} has area set to -1\n", n.cluster);
        }
        if n.areaportal
            && let Some(head) = n.brushlist.head()
        {
            let b = &self.brushes[head.original];
            // check if the areaportal touches two areas
            if b.portalareas[0] == -1 || b.portalareas[1] == -1 {
                printf!("WARNING: areaportal brush {} doesn't touch two areas\n", b.brushnum);
            }
        }
    }

    /// `FloodAreas`: marks each leaf with an area, bounded by
    /// CONTENTS_AREAPORTAL.
    pub fn flood_areas(&mut self, tree: &mut Tree) -> Result<()> {
        qprintf!("--- FloodAreas ---\n");
        self.find_areas_r(tree, tree.headnode)?;
        // check for areaportal brushes that don't touch two areas
        self.check_areas_r(tree, tree.headnode);
        qprintf!("{:5} areas\n", self.portal_stats.c_areas);
        Ok(())
    }

    /// `FillOutside_r`.
    fn fill_outside_r(&mut self, tree: &mut Tree, node: usize) {
        if tree.nodes[node].planenum != PLANENUM_LEAF {
            let [c0, c1] = tree.nodes[node].children;
            self.fill_outside_r(tree, c0);
            self.fill_outside_r(tree, c1);
            return;
        }
        // anything not reachable by an entity
        // can be filled away
        let n = &mut tree.nodes[node];
        if n.occupied == 0 {
            if !n.opaque {
                self.portal_stats.c_outside += 1;
                n.opaque = true;
            } else {
                self.portal_stats.c_solid += 1;
            }
        } else {
            self.portal_stats.c_inside += 1;
        }
    }

    /// `FillOutside`: fills all nodes that can't be reached by entities.
    pub fn fill_outside(&mut self, tree: &mut Tree) {
        self.portal_stats.c_outside = 0;
        self.portal_stats.c_inside = 0;
        self.portal_stats.c_solid = 0;
        qprintf!("--- FillOutside ---\n");
        self.fill_outside_r(tree, tree.headnode);
        qprintf!("{:5} solid leafs\n", self.portal_stats.c_solid);
        qprintf!("{:5} leafs filled\n", self.portal_stats.c_outside);
        qprintf!("{:5} inside leafs\n", self.portal_stats.c_inside);
    }
}
