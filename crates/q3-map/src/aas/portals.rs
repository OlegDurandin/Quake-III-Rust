//! bspc portals.c. Lists retain the head insertion order of portal_t.
use super::winding::*;
use super::{input::winding_is_tiny, planes::Planes, tree::Tree};
use crate::{Error, Result, Vec3, bsp::fp::dot, bspfile::Entity, polylib::Winding};
use q3_shared::surfaceflags::CONTENTS_SOLID;
#[derive(Clone)]
pub(super) struct Portal {
    pub flags: i32,
    pub ends: [usize; 2],
    pub plane: usize,
    pub w: Winding,
}
pub(super) struct Portals {
    pub faces: Vec<Portal>,
    pub links: Vec<Vec<usize>>,
}
impl Portals {
    /// `AddPortalToNodes`.
    /// Includes `AllocPortal`.
    fn add(&mut self, ends: [usize; 2], plane: usize, w: Winding) {
        for n in ends {
            self.links[n].push(self.faces.len())
        }
        self.faces.push(Portal {
            flags: 0,
            ends,
            plane,
            w,
        })
    }
    /// `MakeHeadnodePortals`.
    /// Includes `AllocNode`.
    fn head(tree: &Tree, ps: &mut Planes) -> Result<Self> {
        let outside = tree.nodes.len();
        let mut result = Self {
            faces: vec![],
            links: vec![vec![]; outside + 1],
        };
        let mut nums = [0; 6];
        for k in 0..3 {
            let mut n = Vec3::ZERO;
            n[k] = 1.;
            nums[k] = ps.find(n, tree.bounds[0][k])?;
            nums[k + 3] = ps.find(-n, -tree.bounds[1][k])?;
        }
        for k in 0..3 {
            for j in [k, k + 3] {
                let p = ps.data[nums[j]];
                let mut w = Some(base_winding_for_plane(p.normal, p.dist)?);
                for (l, &num) in nums.iter().enumerate() {
                    if l != j {
                        let q = ps.data[num];
                        if let Some(v) = w {
                            w = chop_winding_in_place(v, q.normal, q.dist, 0.1)?
                        }
                    }
                }
                if let Some(w) = w {
                    result.add([0, outside], nums[j], w)
                }
            }
        }
        Ok(result)
    }
    /// `MakeNodePortal`.
    /// Includes `BaseWindingForNode`.
    fn node_portal(
        &mut self,
        node: usize,
        id: usize,
        child: [usize; 2],
        parents: &[usize],
        ps: &Planes,
    ) -> Result<()> {
        let p = ps.data[id];
        let mut w = Some(base_winding_for_plane(p.normal, p.dist)?);
        for &num in parents.iter().rev() {
            let p = ps.data[num];
            if let Some(v) = w {
                w = chop_winding_in_place(v, p.normal, p.dist, 0.001)?
            }
        }
        for &i in self.links[node].iter().rev() {
            let f = &self.faces[i];
            let p = ps.data[f.plane ^ usize::from(f.ends[1] == node)];
            if let Some(v) = w {
                w = chop_winding_in_place(v, p.normal, p.dist, 0.1)?
            }
        }
        if let Some(w) = w.filter(|w| !winding_is_tiny(w)) {
            self.add(child, id, w)
        }
        Ok(())
    }
    /// `SplitNodePortals`.
    /// Includes `RemovePortalFromNode`.
    fn split(&mut self, node: usize, id: usize, child: [usize; 2], ps: &Planes) -> Result<()> {
        let p = ps.data[id];
        for i in std::mem::take(&mut self.links[node]).into_iter().rev() {
            let f = &self.faces[i];
            let side = usize::from(f.ends[1] == node);
            let other = f.ends[1 - side];
            let mut ends = f.ends;
            let plane = f.plane;
            self.links[other].retain(|&k| k != i);
            let (front, back) = clip_winding_epsilon(&f.w, p.normal, p.dist, 0.001)?;
            let (front, back) = (
                front.filter(|w| !winding_is_tiny(w)),
                back.filter(|w| !winding_is_tiny(w)),
            );
            let (which, extra) = match (front, back) {
                (None, None) => continue,
                (Some(_), None) => (0, None),
                (None, Some(_)) => (1, None),
                (Some(a), Some(b)) => {
                    self.faces[i].w = a;
                    (0, Some(b))
                }
            };
            ends[side] = child[which];
            self.faces[i].ends = ends;
            for n in ends {
                self.links[n].push(i)
            }
            if let Some(w) = extra {
                ends[side] = child[1];
                self.add(ends, plane, w)
            }
        }
        Ok(())
    }
    /// `MakeTreePortals_r`.
    fn recurse(
        &mut self,
        tree: &Tree,
        node: usize,
        parents: &mut Vec<usize>,
        ps: &Planes,
    ) -> Result<()> {
        if let Some((id, c)) = tree.nodes[node].branch {
            self.node_portal(node, id, c, parents, ps)?;
            self.split(node, id, c, ps)?;
            for (s, n) in c.into_iter().enumerate() {
                parents.push(id ^ s);
                self.recurse(tree, n, parents, ps)?;
                parents.pop();
            }
        }
        Ok(())
    }
    /// `Tree_PruneNodes_r`. Children are allocated after their parent.
    /// Includes `Tree_PruneNodes`.
    fn prune_nodes(tree: &mut Tree) {
        for i in (0..tree.nodes.len()).rev() {
            if let Some((_, c)) = tree.nodes[i].branch {
                if c.iter().all(|&j| {
                    tree.nodes[j].contents & (0x20000000 | CONTENTS_SOLID) == CONTENTS_SOLID
                }) {
                    tree.nodes[i].branch = None;
                    tree.nodes[i].contents = CONTENTS_SOLID
                }
            }
        }
    }
    /// `MakeTreePortals`.
    pub fn build(tree: &mut Tree, ps: &mut Planes) -> Result<Self> {
        Self::prune_nodes(tree);
        let mut out = Self::head(tree, ps)?;
        out.recurse(tree, 0, &mut vec![], ps)?;
        Ok(out)
    }
    /// `PlaceOccupant`.
    fn place(&self, tree: &Tree, ps: &Planes, v: Vec3, seen: &mut [usize]) -> Option<usize> {
        let mut i = 0;
        while let Some((id, c)) = tree.nodes[i].branch {
            let p = ps.data[id];
            i = c[usize::from(dot(v, p.normal) < p.dist)]
        }
        if seen[i] != 0 || tree.nodes[i].contents & CONTENTS_SOLID != 0 {
            return None;
        }
        self.flood_portals(tree, i, seen);
        Some(i)
    }
    /// `FloodPortals`.
    /// Includes `P_AddNodeToList`, `P_NextNodeFromList`, `Portal_EntityFlood`.
    fn flood_portals(&self, tree: &Tree, i: usize, seen: &mut [usize]) {
        let outside = tree.nodes.len();
        seen[i] = 1;
        let mut queue = std::collections::VecDeque::from([i]);
        while let Some(i) = queue.pop_front() {
            for &k in self.links[i].iter().rev() {
                let ends = self.faces[k].ends;
                let n = ends[usize::from(ends[0] == i)];
                if seen[n] == 0 && (n == outside || tree.nodes[n].contents & CONTENTS_SOLID == 0) {
                    seen[n] = seen[i] + 1;
                    queue.push_back(n)
                }
            }
        }
    }
    /// `LeakFile`. Trace decreasing flood distances back to the entity.
    /// Includes `WindingCenter`.
    fn leak_file(
        &self,
        seen: &[usize],
        seeds: &std::collections::HashMap<usize, Vec3>,
        output: &std::path::Path,
    ) -> Result<()> {
        use std::fmt::Write;
        let mut line = String::new();
        let mut node = seen.len() - 1;
        while seen[node] > 1 {
            let mut distance = seen[node];
            let mut next = None;
            for &i in self.links[node].iter().rev() {
                let p = &self.faces[i];
                let other = p.ends[usize::from(p.ends[0] == node)];
                if seen[other] > 0 && seen[other] < distance {
                    distance = seen[other];
                    next = Some((other, p.w.center()));
                }
            }
            let (other, v) = next.ok_or_else(|| Error("broken leak path".into()))?;
            node = other;
            writeln!(line, "{:.6} {:.6} {:.6}", v[0], v[1], v[2]).unwrap();
        }
        let v = seeds[&node];
        writeln!(line, "{:.6} {:.6} {:.6}", v[0], v[1], v[2]).unwrap();
        std::fs::write(output.with_extension("lin"), line).map_err(|e| Error(e.to_string()))
    }
    /// `FloodEntities`.
    /// Includes `FillOutside`, `FillOutside_r`.
    pub fn fill(
        &self,
        tree: &mut Tree,
        ps: &Planes,
        entities: &[Entity],
        output: &std::path::Path,
    ) -> Result<()> {
        let mut seen = vec![0; self.links.len()];
        let mut seeds = std::collections::HashMap::new();
        let mut inside = false;
        for e in entities.iter().skip(1) {
            let mut v = e.vector_for_key("origin");
            if v == Vec3::ZERO {
                continue;
            }
            v[2] += 1.;
            if e.value_for_key("classname") == "info_player_start" {
                'nudge: for x in [-16., 0., 16.] {
                    for y in [-16., 0., 16.] {
                        if let Some(seed) = self.place(tree, ps, v + Vec3([x, y, 0.]), &mut seen) {
                            seeds.insert(seed, e.vector_for_key("origin"));
                            inside = true;
                            break 'nudge;
                        }
                    }
                }
            } else if let Some(seed) = self.place(tree, ps, v, &mut seen) {
                inside = true;
                seeds.insert(seed, e.vector_for_key("origin"));
            }
        }
        if seen[tree.nodes.len()] != 0 {
            self.leak_file(&seen, &seeds, output)?;
            return Err(Error("AAS flood reached outside".into()));
        }
        if !inside {
            return Err(Error("AAS flood leaked or found no interior entity".into()));
        }
        for (n, seen) in tree.nodes.iter_mut().zip(seen) {
            if n.branch.is_none() && seen == 0 {
                n.contents |= CONTENTS_SOLID;
            }
        }
        Ok(())
    }
}
