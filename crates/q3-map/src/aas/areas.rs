//! Temporary convex areas in aas_create.c, aas_gsubdiv.c and aas_*merging.c.
//! An area is identified by its leaf index. Merged leaves forward to the new area.
use super::winding::*;
use super::{
    config::Config,
    input::winding_is_tiny,
    planes::Planes,
    portals::{Portal, Portals},
    store::area_contents,
    tree::{Node, Tree},
};
use crate::{Result, Vec3, bsp::fp::dot, polylib::Winding};
use q3_botlib::aasfile::*;
use q3_shared::surfaceflags::*;
struct Areas<'a> {
    tree: &'a mut Tree,
    p: &'a mut Portals,
    ps: &'a mut Planes,
    cfg: &'a Config,
    order: Vec<usize>,
    solid: usize,
}
impl Areas<'_> {
    /// `AAS_CreateAreas_r`.
    /// Includes `AAS_CreateAreas`.
    fn visit(&mut self, n: usize, visited: &mut [bool]) {
        let node = &self.tree.nodes[n];
        if let Some((_, c)) = node.branch {
            for k in c {
                self.visit(k, visited)
            }
            return;
        }
        if node.contents & CONTENTS_SOLID != 0 {
            return;
        }
        self.create_area(n, visited);
    }
    /// `AAS_CreateArea`.
    /// Includes `AAS_GroundFace`, `AAS_AllocTmpArea`.
    fn create_area(&mut self, n: usize, visited: &mut [bool]) {
        let node = &self.tree.nodes[n];
        self.order.push(n);
        for &i in self.p.links[n].iter().rev() {
            if visited[i] {
                continue;
            }
            visited[i] = true;
            let f = &mut self.p.faces[i];
            if f.ends[1] == n {
                f.ends.swap(0, 1);
                f.w = f.w.reverse();
                f.plane ^= 1;
            }
            let c = node.contents;
            let other = self.tree.nodes[f.ends[1]].contents;
            let liquid = CONTENTS_WATER | CONTENTS_LAVA | CONTENTS_SLIME;
            if other & (CONTENTS_SOLID | CONTENTS_PLAYERCLIP) != 0 {
                f.flags |= FACE_SOLID;
                if dot(-self.cfg.gravity, self.ps.data[f.plane].normal) > self.cfg.steepness {
                    f.flags |= FACE_GROUND
                }
                f.ends[1] = self.solid;
            } else if c & liquid != 0 {
                f.flags |= FACE_LIQUID;
                if other & liquid == 0 {
                    f.flags |= FACE_LIQUIDSURFACE
                }
            }
            if (other | c) & 0x20000000 != 0 {
                f.flags |= FACE_LADDER
            }
        }
    }
    fn inner(&self, i: usize, n: usize) -> usize {
        let f = &self.p.faces[i];
        f.plane ^ usize::from(f.ends[1] == n)
    }
    /// `AAS_GapFace`.
    fn gap(&self, i: usize, n: usize) -> bool {
        self.p.faces[i].flags & (FACE_GROUND | FACE_SOLID) == 0
            && dot(-self.cfg.gravity, self.ps.data[self.inner(i, n)].normal) > self.cfg.steepness
    }
    /// Includes `AAS_RemoveFaceFromArea`, `AAS_FreeTmpFace`.
    fn remove(&mut self, i: usize) {
        for n in self.p.faces[i].ends {
            if n != self.solid {
                self.p.links[n].retain(|&v| v != i)
            }
        }
    }
    /// Includes `AAS_AddFaceSideToArea`, `AAS_AllocTmpFace`.
    fn add(&mut self, f: Portal) {
        for n in f.ends {
            if n != self.solid {
                self.p.links[n].insert(0, self.p.faces.len())
            }
        }
        self.p.faces.push(f)
    }
    /// `AAS_TryMergeFaces`.
    /// Includes `TryMergeWinding`.
    fn try_merge_faces(&mut self, i: usize, k: usize) -> Result<bool> {
        let (a, b) = (&self.p.faces[i], &self.p.faces[k]);
        if a.flags != b.flags || a.ends != b.ends || a.plane != b.plane {
            return Ok(false);
        }
        let normal = self.ps.data[a.plane].normal;
        let winding = if !a.ends.contains(&self.solid) {
            Some(merge_windings(&mut a.w.clone(), &mut b.w.clone(), normal)?)
        } else {
            try_merge_winding(&a.w, &b.w, normal)
        };
        if let Some(w) = winding {
            self.p.faces[i].w = w;
            self.remove(k);
            return Ok(true);
        }
        Ok(false)
    }
    /// `AAS_MergeAreaFaces`.
    fn merge_area_faces(&mut self) -> Result<()> {
        for n in self.order.clone().into_iter().rev() {
            'restart: loop {
                let ids = self.p.links[n].clone();
                for (j, &i) in ids.iter().enumerate() {
                    for &k in &ids[j + 1..] {
                        if self.try_merge_faces(i, k)? {
                            // C initializes lasttmparea to the head before its first iteration.
                            if Some(&n) == self.order.last() {
                                break 'restart;
                            }
                            continue 'restart;
                        }
                    }
                }
                break;
            }
        }
        Ok(())
    }
    /// `AAS_CanMergePlaneFaces`.
    fn can_merge_plane_faces(&self, n: usize, plane: usize) -> bool {
        let mut faces = self.p.links[n]
            .iter()
            .map(|&i| &self.p.faces[i])
            .filter(|f| f.plane >> 1 == plane >> 1);
        let Some(first) = faces.next() else {
            return false;
        };
        let mut multiple = false;
        for f in faces {
            if f.ends != first.ends || f.flags != first.flags {
                return false;
            }
            multiple = true;
        }
        multiple
    }
    /// `AAS_MergePlaneFaces`, using `MergeWindings` and `RemoveEqualPoints`.
    fn merge_plane_faces(&mut self, n: usize, plane: usize) -> Result<()> {
        let ids = self.p.links[n].clone();
        let mut iter = ids.into_iter();
        if let Some(i) = iter.find(|&i| self.p.faces[i].plane == plane) {
            for k in iter {
                if self.p.faces[k].plane >> 1 != plane >> 1 {
                    continue;
                }
                let w = merge_windings(
                    &mut self.p.faces[i].w.clone(),
                    &mut self.p.faces[k].w.clone(),
                    self.ps.data[plane].normal,
                )?;
                self.p.faces[i].w = w;
                self.remove(k);
            }
        }
        Ok(())
    }
    /// `AAS_MergeAreaPlaneFaces`.
    fn merge_area_plane_faces(&mut self) -> Result<()> {
        for n in self.order.clone().into_iter().rev() {
            while let Some(plane) = self.p.links[n]
                .iter()
                .map(|&i| self.p.faces[i].plane)
                .find(|&p| self.can_merge_plane_faces(n, p))
            {
                self.merge_plane_faces(n, plane)?;
            }
        }
        Ok(())
    }
    /// `AAS_SplitWinding`.
    fn cut(&self, n: usize, id: usize) -> Result<Option<Winding>> {
        let p = self.ps.data[id];
        let mut w = Some(base_winding_for_plane(p.normal, p.dist)?);
        for &i in &self.p.links[n] {
            let Some(v) = w else { break };
            let p = self.ps.data[self.inner(i, n)];
            w = chop_winding_in_place(v, p.normal, p.dist, 0.)?;
        }
        Ok(w)
    }
    /// `AAS_TestSplitPlane`.
    fn score(&self, n: usize, id: usize, normal: Vec3, d: f32) -> Result<Option<i32>> {
        if self.cut(n, id)?.is_none() {
            return Ok(None);
        }
        let mut score = 100;
        for &i in &self.p.links[n] {
            let f = &self.p.faces[i];
            if f.plane >> 1 == id >> 1 {
                return Ok(None);
            }
            let (mut lo, mut hi) = (0f32, 0f32);
            for &v in &f.w.p {
                let h = dot(normal, v) - d;
                lo = lo.min(h);
                hi = hi.max(h);
            }
            if f64::from(lo) < -0.4 && f64::from(hi) > 0.4 {
                score -= 1 + 2 * i32::from(f.flags & FACE_GROUND != 0)
            }
            if (f64::from(hi) > 0.2 && hi < 1.) || (f64::from(lo) < -0.2 && lo > -1.) {
                score -= 1000
            }
        }
        Ok(Some(score))
    }
    /// `AAS_FindBestAreaSplitPlane`.
    /// Includes `FindPlaneSeperatingWindings`.
    fn best(&mut self, n: usize) -> Result<Option<usize>> {
        let mut best = None;
        let mut value = -999999;
        let ids = &self.p.links[n];
        for (j, &a) in ids.iter().enumerate() {
            let f = &self.p.faces[a];
            if winding_is_tiny(&f.w) {
                continue;
            }
            let g = f.flags & FACE_GROUND != 0;
            let gap = self.gap(a, n);
            if !g && !gap {
                continue;
            }
            for &b in &ids[j + 1..] {
                let other = &self.p.faces[b];
                if !(g && self.gap(b, n) || gap && other.flags & FACE_GROUND != 0) {
                    continue;
                }
                if let Some((mut normal, d)) =
                    find_plane_seperating_windings(&f.w, &other.w, -self.cfg.gravity)
                {
                    super::planes::snap_vector(&mut normal);
                    let id = self.ps.find(normal, d)?;
                    if let Some(s) = self.score(n, id, normal, d)? {
                        if s > value {
                            value = s;
                            best = Some((normal, d))
                        }
                    }
                }
            }
        }
        // Later candidates can insert a newer matching plane in the hash chain.
        // AAS_SubdivideArea_r looks up the winning coefficients again.
        best.map(|(normal, d)| self.ps.find(normal, d)).transpose()
    }
    /// `AAS_SplitArea`.
    /// Includes `AAS_SplitFace`, `AAS_AllocTmpNode`. Updating the shared node also
    /// covers `AAS_RefreshLadderSubdividedTree_r`.
    fn subdivide(&mut self, n: usize, id: usize, w: Winding) -> Result<[usize; 2]> {
        let plane = self.ps.data[id];
        let first = self.tree.nodes.len();
        let c = [first, first + 1];
        for _ in c {
            self.tree.nodes.push(self.tree.nodes[n].clone());
            self.p.links.push(vec![])
        }
        self.tree.nodes[n].branch = Some((id, c));
        self.order.extend(c);
        let ids = std::mem::take(&mut self.p.links[n]);
        self.add(Portal {
            ends: c,
            flags: 0,
            plane: id,
            w,
        });
        for i in ids {
            let f = self.p.faces[i].clone();
            self.remove(i);
            let (a, b) = clip_winding_epsilon(&f.w, plane.normal, plane.dist, 0.2)?;
            for (child, w) in c.into_iter().zip([a, b]) {
                // qbsp.h enables the DEBUG tiny-fragment check in AAS_SplitFace.
                let Some(w) = w.filter(|part| !winding_is_tiny(part)) else {
                    continue;
                };
                let mut ends = f.ends;
                ends[usize::from(ends[1] == n)] = child;
                self.add(Portal {
                    ends,
                    w,
                    flags: f.flags,
                    plane: f.plane,
                });
            }
        }
        Ok(c)
    }
    /// `AAS_LadderSubdivideArea_r`.
    fn ladder(&mut self, n: usize) -> Result<Option<usize>> {
        let node = &self.tree.nodes[n];
        if node.contents & (CONTENTS_WATER | CONTENTS_LAVA | CONTENTS_SLIME) != 0
            || node.presence & PRESENCE_NORMAL != 0
        {
            return Ok(None);
        }
        let mut low = None;
        let mut ground = vec![];
        for &i in &self.p.links[n] {
            let f = &self.p.faces[i];
            if f.flags & FACE_LADDER != 0 {
                if self.ps.data[f.plane].normal[2] > -0.1 {
                    for &v in &f.w.p {
                        if low.is_none_or(|p: Vec3| v[2] < p[2]) {
                            low = Some(v)
                        }
                    }
                }
            } else if f.flags & FACE_GROUND != 0 {
                ground.push(self.ps.data[f.plane])
            }
        }
        let Some(v) = low else { return Ok(None) };
        if ground.is_empty()
            || ground
                .iter()
                .any(|p| (dot(v, p.normal) - p.dist).abs() < 1.)
        {
            return Ok(None);
        }
        Ok(Some(self.ps.find(Vec3([0., 0., 1.]), v[2])?))
    }
    /// `AAS_SubdivideArea_r`.
    /// Includes `AAS_GravitationalSubdivision_r`, `AAS_LadderSubdivision_r`.
    fn recurse(&mut self, n: usize, ladder: bool) -> Result<()> {
        let id = if ladder {
            self.ladder(n)?
        } else {
            self.best(n)?
        };
        if let Some(id) = id {
            if let Some(w) = self.cut(n, id)? {
                for c in self.subdivide(n, id, w)? {
                    self.recurse(c, ladder)?
                }
            }
        }
        Ok(())
    }
    /// `AAS_TryMergeFaceAreas`.
    /// Includes `NonConvex`.
    fn join(&mut self, i: usize) -> bool {
        let [a, b] = self.p.faces[i].ends;
        let na = &self.tree.nodes[a];
        let nb = &self.tree.nodes[b];
        if na.presence != nb.presence
            || area_contents(na.contents) != area_contents(nb.contents)
            || na.model != nb.model
        {
            return false;
        }
        let mut outer = [vec![], vec![]];
        let mut flags = [0, 0];
        for (j, [n, other]) in [[a, b], [b, a]].into_iter().enumerate() {
            for &k in &self.p.links[n] {
                let f = &self.p.faces[k];
                if f.ends.contains(&other) {
                    continue;
                }
                outer[j].push(k);
                flags[j] |= f.flags;
                if self.gap(k, n) {
                    flags[j] |= FACE_GAP
                }
            }
        }
        if (flags[0] & FACE_GAP != 0 && flags[1] & FACE_GROUND != 0)
            || (flags[1] & FACE_GAP != 0 && flags[0] & FACE_GROUND != 0)
        {
            return false;
        }
        for (j, n) in [a, b].into_iter().enumerate() {
            for &k in &outer[j] {
                let p = self.ps.data[self.inner(k, n)];
                if outer[1 - j].iter().any(|&v| {
                    self.p.faces[v]
                        .w
                        .p
                        .iter()
                        .any(|&pt| f64::from(dot(pt, p.normal) - p.dist) < -0.3)
                }) {
                    return false;
                }
            }
        }
        let new = self.tree.nodes.len();
        self.tree.nodes.push(na.clone());
        self.p.links.push(vec![]);
        self.order.push(new);
        for (n, ids) in [a, b].into_iter().zip(outer) {
            for k in ids {
                let f = &mut self.p.faces[k];
                f.ends[usize::from(f.ends[1] == n)] = new;
                self.p.links[new].insert(0, k)
            }
            self.tree.nodes[n].alias = Some(new);
            self.p.links[n].clear()
        }
        true
    }
    /// `AAS_MergeAreas`.
    /// Includes `AAS_GroundArea`.
    fn merge(&mut self) {
        for ground in [true, false] {
            loop {
                let mut count = 0;
                for n in self.order.clone().into_iter().rev() {
                    for i in self.p.links[n].clone() {
                        let ends = self.p.faces[i].ends;
                        if ends.contains(&self.solid) {
                            continue;
                        }
                        if ground
                            && !ends.iter().all(|&a| {
                                self.p.links[a]
                                    .iter()
                                    .any(|&i| self.p.faces[i].flags & FACE_GROUND != 0)
                            })
                        {
                            continue;
                        }
                        if self.join(i) {
                            count += 1;
                            break;
                        }
                    }
                }
                if count == 0 {
                    break;
                }
            }
        }
    }
    /// `AAS_PruneNodes_r`.
    /// Includes `AAS_PruneNodes`, `AAS_RefreshMergedTree_r`.
    fn prune(&mut self, mut n: usize) -> Option<usize> {
        while let Some(k) = self.tree.nodes[n].alias {
            n = k
        }
        if let Some((_, c)) = self.tree.nodes[n].branch {
            let [a, b] = c.map(|k| self.prune(k));
            if a != b {
                return None;
            }
            let v = a?;
            self.tree.nodes[n].branch = None;
            self.tree.nodes[n].alias = Some(v);
            Some(v)
        } else if self.tree.nodes[n].contents & CONTENTS_SOLID != 0 {
            Some(self.solid)
        } else {
            Some(n)
        }
    }
    /// `AAS_FlipFace`. Both links are reinserted at the head.
    /// Uses `ReverseWinding` when exchanging the face sides.
    fn flip_face(&mut self, id: usize) {
        let f = &mut self.p.faces[id];
        f.ends.swap(0, 1);
        f.plane ^= 1;
        f.w = f.w.reverse();
        for n in f.ends {
            self.p.links[n].retain(|&i| i != id);
            self.p.links[n].insert(0, id);
        }
    }
    /// `AAS_FlipSharedFaces`.
    fn flip(&mut self) {
        for n in self.order.clone().into_iter().rev() {
            let mut first = self.p.links[n].first().copied();
            while let Some(i) = first {
                let next = |links: &[usize], id| {
                    links
                        .iter()
                        .position(|&x| x == id)
                        .and_then(|pos| links.get(pos + 1))
                        .copied()
                };
                let a = self.p.faces[i].ends;
                if a[1] != self.solid {
                    let mut second = next(&self.p.links[n], i);
                    while let Some(k) = second {
                        if self.p.faces[k].ends == [a[1], a[0]] {
                            self.flip_face(k);
                        }
                        second = next(&self.p.links[n], k);
                    }
                }
                first = next(&self.p.links[n], i);
            }
        }
    }
    /// `AAS_MeltAreaFaceWindings`.
    /// Includes `AAS_MeltFaceWinding`, `AAS_MeltFaceWindingsOfArea`, `AddWindingPoint`, `PointOnWinding`.
    fn melt(&mut self) -> Result<()> {
        for &n in self.order.iter().rev() {
            for &i in &self.p.links[n] {
                for &k in &self.p.links[n] {
                    if i == k {
                        continue;
                    }
                    let pts = self.p.faces[k].w.p.clone();
                    let f = &mut self.p.faces[i];
                    let p = self.ps.data[f.plane];
                    for v in pts {
                        if let Some(at) = point_on_winding(&f.w, p.normal, p.dist, v) {
                            f.w = add_winding_point(&f.w, v, at)?
                        }
                    }
                }
            }
        }
        Ok(())
    }
    /// `AAS_RemoveTinyFaces`.
    fn remove_tiny_faces(&mut self) {
        for n in self.order.clone() {
            for i in self.p.links[n].clone() {
                if winding_area(&self.p.faces[i].w) < 1. {
                    self.remove(i)
                }
            }
        }
    }
    /// `AAS_RemoveAreaFaceColinearPoints`.
    /// Includes `RemoveColinearPoints`.
    fn colinear(&mut self) -> Result<()> {
        for &n in self.order.iter().rev() {
            for &i in &self.p.links[n] {
                remove_colinear_points(&mut self.p.faces[i].w)?
            }
        }
        Ok(())
    }
}
/// `AAS_Create`, processing the temporary areas after the interior flood.
/// Includes `AAS_InitTmpAAS`, `AAS_GravitationalSubdivision`, `AAS_LadderSubdivision`.
pub(super) fn refine(
    tree: &mut Tree,
    p: &mut Portals,
    ps: &mut Planes,
    cfg: &Config,
) -> Result<()> {
    let solid = tree.nodes.len();
    tree.nodes.push(Node {
        contents: CONTENTS_SOLID,
        ..Default::default()
    });
    let mut a = Areas {
        tree,
        p,
        ps,
        cfg,
        solid,
        order: vec![],
    };
    let mut vis = vec![false; a.p.faces.len()];
    a.visit(0, &mut vis);
    a.merge_area_faces()?;
    for n in a.order.clone() {
        a.recurse(n, false)?
    }
    a.merge_area_faces()?;
    a.colinear()?;
    a.merge();
    a.prune(0);
    a.flip();
    a.colinear()?;
    a.merge_area_faces()?;
    a.merge_area_plane_faces()?;
    for n in a.order.clone() {
        if !a.p.links[n].is_empty() {
            a.recurse(n, true)?
        }
    }
    a.melt()?;
    a.remove_tiny_faces();
    Ok(())
}
