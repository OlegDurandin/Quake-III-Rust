use super::*;
/// `Winding_PlanesConcave`.
fn concave(a: &Portal, b: &Portal) -> bool {
    a.w.iter().any(|&v| f64::from(b.plane.distance(v)) > 0.2)
        || b.w.iter().any(|&v| f64::from(a.plane.distance(v)) > 0.2)
}
/// `TryMergeWinding`.
fn merge_winding(a: &[Vec3], b: &[Vec3], n: Vec3) -> Option<Vec<Vec3>> {
    let near = |p: Vec3, q: Vec3| (0..3).all(|k| f64::from((p[k] - q[k]).abs()) <= 0.1);
    let (i, j) = (0..a.len()).find_map(|i| {
        (0..b.len())
            .find(|&j| near(a[i], b[(j + 1) % b.len()]) && near(a[(i + 1) % a.len()], b[j]))
            .map(|j| (i, j))
    })?;
    let p = a[i];
    let q = a[(i + 1) % a.len()];
    let d1 = f64::from(dot(
        b[(j + 2) % b.len()] - p,
        vector_normalize(cross(n, p - a[(i + a.len() - 1) % a.len()])).0,
    ));
    let d2 = f64::from(dot(
        b[(j + b.len() - 1) % b.len()] - q,
        vector_normalize(cross(n, a[(i + 2) % a.len()] - q)).0,
    ));
    if d1 > 0.005 || d2 > 0.005 {
        return None;
    }
    let mut w = vec![];
    for k in 1..a.len() {
        if k != 1 || d2 < -0.005 {
            w.push(a[(i + k) % a.len()])
        }
    }
    for k in 1..b.len() {
        if k != 1 || d1 < -0.005 {
            w.push(b[(j + k) % b.len()])
        }
    }
    (w.len() <= 64).then_some(w)
}
impl Graph {
    /// `TryMergeLeaves`.
    fn try_merge(&mut self, a: usize, b: usize) -> bool {
        if a == b {
            return false;
        }
        for p in self.faces[a]
            .iter()
            .chain(self.leaves[a].iter().map(|&i| &self.portals[i]))
            .filter(|p| p.dest != b)
        {
            if self.faces[b]
                .iter()
                .chain(self.leaves[b].iter().map(|&i| &self.portals[i]))
                .any(|q| q.dest != a && concave(p, q))
            {
                return false;
            }
        }
        let mut faces = std::mem::take(&mut self.faces[a]);
        faces.append(&mut self.faces[b]);
        self.faces[b] = faces;
        let mut joined = vec![];
        for (leaf, other) in [(a, b), (b, a)] {
            for i in std::mem::take(&mut self.leaves[leaf]) {
                if self.portals[i].dest == other {
                    self.portals[i].removed = true
                } else {
                    joined.push(i)
                }
            }
        }
        self.leaves[b] = joined;
        self.merged[a] = Some(b);
        true
    }
    /// `MergeLeaves` / `UpdatePortals`.
    pub(super) fn merge_leaves(&mut self) {
        loop {
            let mut changed = false;
            for a in 0..self.leaves.len() {
                if self.merged[a].is_some() {
                    continue;
                }
                for k in 0..self.leaves[a].len() {
                    let p = &self.portals[self.leaves[a][k]];
                    if !p.hint && !p.removed && self.try_merge(a, p.dest) {
                        for j in 0..self.portals.len() {
                            if !self.portals[j].removed {
                                self.portals[j].dest = self.root(self.portals[j].dest)
                            }
                        }
                        changed = true;
                        break;
                    }
                }
            }
            if !changed {
                break;
            }
        }
    }
    /// `MergeLeafPortals`.
    pub(super) fn merge_leaf_portals(&mut self) {
        for leaf in &self.leaves {
            'again: loop {
                for (k, &i) in leaf.iter().enumerate() {
                    if self.portals[i].removed {
                        continue;
                    }
                    for &j in &leaf[k + 1..] {
                        let p = &self.portals[i];
                        let q = &self.portals[j];
                        if q.removed || q.dest != p.dest {
                            continue;
                        }
                        if let Some(w) = merge_winding(&p.w, &q.w, p.plane.n) {
                            self.portals[i].hint |= q.hint;
                            self.portals[i].w = w;
                            self.portals[i].set_sphere();
                            self.portals[j].removed = true;
                            continue 'again;
                        }
                    }
                }
                break;
            }
        }
    }
}
