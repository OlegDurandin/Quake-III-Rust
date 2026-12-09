//! q3map/visflow.c
use super::*;
use std::borrow::Cow;

/// `VisChopWinding` / `PassageChopWinding`. Both C versions retain the
/// original polygon when the fixed scratch winding would overflow.
fn chop<'a>(w: Cow<'a, [Vec3]>, plane: Plane) -> Option<Cow<'a, [Vec3]>> {
    let mut dist = [0.; 65];
    let mut side = [0i8; 65];
    let mut front = false;
    let mut back = false;
    for (i, &p) in w.iter().enumerate() {
        dist[i] = plane.distance(p);
        let d = f64::from(dist[i]);
        side[i] = if d > 0.1 {
            front = true;
            1
        } else if d < -0.1 {
            back = true;
            -1
        } else {
            0
        };
    }
    if !back {
        return Some(w);
    }
    if !front {
        return None;
    }
    let n = w.len();
    side[n] = side[0];
    dist[n] = dist[0];
    let mut out = Vec::with_capacity(12);
    for (i, &p) in w.iter().enumerate() {
        if out.len() == 12 {
            return Some(w);
        }
        if side[i] >= 0 {
            out.push(p)
        }
        if side[i] * side[i + 1] != -1 {
            continue;
        }
        if out.len() == 12 {
            return Some(w);
        }
        let q = w[(i + 1) % n];
        let t = dist[i] / (dist[i] - dist[i + 1]);
        out.push(Vec3(std::array::from_fn(|j| match plane.n[j] {
            1. => plane.d,
            -1. => -plane.d,
            _ => t.mul_add(q[j] - p[j], p[j]),
        })));
    }
    Some(Cow::Owned(out))
}

/// `AddSeperators`. Emit in winding order, stopping when clipping fails.
fn separators(src: &[Vec3], pass: &[Vec3], flip: bool, mut emit: impl FnMut(Plane) -> bool) {
    for (i, &p) in src.iter().enumerate() {
        let l = (i + 1) % src.len();
        let edge = src[l] - p;
        for (j, &q) in pass.iter().enumerate() {
            let n = cross(edge, q - p);
            let len = dot(n, n);
            if f64::from(len) < 0.1 {
                continue;
            }
            let n = n * ((1. / f64::from(len).sqrt()) as f32);
            let mut plane = Plane { n, d: dot(q, n) };
            let Some(d) = src
                .iter()
                .enumerate()
                .filter(|(k, _)| *k != i && *k != l)
                .map(|(_, &v)| f64::from(plane.distance(v)))
                .find(|d| d.abs() > 0.1)
            else {
                continue;
            };
            if d > 0. {
                plane = plane.flipped()
            }
            let mut positive = false;
            let mut negative = false;
            for (k, &v) in pass.iter().enumerate() {
                if k == j {
                    continue;
                }
                let d = f64::from(plane.distance(v));
                if d < -0.1 {
                    negative = true;
                    break;
                }
                positive |= d > 0.1;
            }
            if negative || !positive {
                continue;
            }
            if !emit(if flip { plane.flipped() } else { plane }) {
                return;
            }
            break;
        }
    }
}
/// `ClipToSeperators` with the original partial separator cache.
fn clip<'a>(
    src: &[Vec3],
    pass: &[Vec3],
    mut w: Cow<'a, [Vec3]>,
    p: &Portal,
    flip: bool,
    cache: &mut Vec<Plane>,
) -> Option<Cow<'a, [Vec3]>> {
    if !cache.is_empty() {
        for &pl in cache.iter() {
            w = chop(w, pl)?
        }
        return Some(w);
    }
    let mut target = Some(w);
    separators(src, pass, flip, |pl| {
        cache.push(pl);
        let d = pl.distance(p.center);
        if d < -p.radius {
            target = None
        } else if d <= p.radius {
            target = chop(target.take().unwrap(), pl)
        }
        target.is_some()
    });
    target
}
impl Graph {
    /// `CreatePassages`.
    fn passages(&self, i: usize, flood: &[Bits]) -> Vec<Bits> {
        let p = &self.portals[i];
        if p.removed {
            return vec![];
        }
        self.leaves[p.dest]
            .iter()
            .map(|&j| {
                let q = &self.portals[j];
                if q.removed {
                    return vec![];
                }
                let mut planes = vec![];
                separators(&p.w, &q.w, false, |pl| {
                    planes.push(pl);
                    true
                });
                separators(&q.w, &p.w, true, |pl| {
                    planes.push(pl);
                    true
                });
                let mut bits = vec![0; flood[i].len()];
                for (word, (&a, &b)) in flood[i].iter().zip(&flood[j]).enumerate() {
                    let mut candidates = a & b;
                    while candidates != 0 {
                        let bit = candidates.trailing_zeros() as usize;
                        candidates &= candidates - 1;
                        let r = &self.portals[word * 64 + bit];
                        if planes.iter().any(|pl| {
                            f64::from(pl.distance(r.center)) < -f64::from(r.radius) + 0.1
                                || !r.w.iter().any(|&v| f64::from(pl.distance(v)) > 0.1)
                        }) {
                            continue;
                        }
                        if planes
                            .iter()
                            .try_fold(Cow::Borrowed(r.w.as_slice()), |w, &pl| chop(w, pl))
                            .is_some()
                        {
                            bits[word] |= 1 << bit
                        }
                    }
                }
                bits
            })
            .collect()
    }
    /// `SortPortals`.
    fn sort_portals(&self, no_sort: bool, flood: &[Bits]) -> Vec<usize> {
        let mut order: Vec<_> = (0..self.portals.len()).collect();
        if !no_sort {
            let counts: Vec<i32> = flood
                .iter()
                .map(|b| b.iter().map(|x| x.count_ones() as i32).sum())
                .collect();
            crate::bsp::qsort::qsort(&mut order, |&a, &b| counts[a] - counts[b])
        }
        order
    }
    /// `CalcPortalVis`, `CalcPassageVis`, `CalcPassagePortalVis` dispatch through the shared worker pool.
    pub(super) fn flow(&self, o: &Options, flood: &[Bits]) -> Vec<Bits> {
        let order = self.sort_portals(o.no_sort, flood);
        let passages = if o.no_passage {
            None
        } else {
            Some(parallel(o.threads, order.len(), |i| {
                self.passages(i, flood)
            }))
        };
        let mut rank = vec![0; order.len()];
        for (k, &i) in order.iter().enumerate() {
            rank[i] = k;
        }
        let done: Vec<OnceLock<Bits>> = order.iter().map(|_| OnceLock::new()).collect();
        o.threads.run_on_individual(order.len(), false, |k| {
            let i = order[k];
            let mut vis = vec![0; flood[i].len()];
            if !self.portals[i].removed {
                let flow = Flow {
                    g: self,
                    base: i,
                    flood,
                    done: &done,
                    rank: &rank,
                    passages: passages.as_deref(),
                };
                if o.no_passage {
                    flow.portal_flow(&mut vis)
                } else if o.passage_only {
                    flow.passage_flow(&mut vis)
                } else {
                    flow.passage_portal_flow(&mut vis)
                }
            }
            done[i].set(vis).unwrap();
        });
        done.into_iter().map(|x| x.into_inner().unwrap()).collect()
    }
}
struct Flow<'a> {
    g: &'a Graph,
    base: usize,
    flood: &'a [Bits],
    done: &'a [OnceLock<Bits>],
    rank: &'a [usize],
    passages: Option<&'a [Vec<Bits>]>,
}
impl Flow<'_> {
    /// `PortalFlow`.
    fn portal_flow(&self, vis: &mut Bits) {
        self.recursive_leaf_flow(
            self.base,
            &self.g.portals[self.base].w,
            None,
            &self.flood[self.base],
            vis,
        )
    }
    /// `PassageFlow`.
    fn passage_flow(&self, vis: &mut Bits) {
        self.recursive_passage_flow(
            self.base,
            &self.flood[self.base],
            self.passages.unwrap(),
            vis,
        )
    }
    /// `PassagePortalFlow`.
    fn passage_portal_flow(&self, vis: &mut Bits) {
        self.recursive_passage_portal_flow(
            self.base,
            &self.g.portals[self.base].w,
            None,
            &self.flood[self.base],
            self.passages.unwrap(),
            vis,
        )
    }
    fn portal_mask(&self, j: usize) -> &[u64] {
        // C consults portalvis for stat_done portals and portalflood otherwise.
        // Partial separator caches make this observable. Reproduce the sorted
        // serial reference: every wait points to an earlier dispatched job.
        if self.rank[j] < self.rank[self.base] {
            self.done[j].wait()
        } else {
            &self.flood[j]
        }
    }
    /// `RecursivePassageFlow`.
    fn recursive_passage_flow(
        &self,
        i: usize,
        might: &[u64],
        passages: &[Vec<Bits>],
        vis: &mut Bits,
    ) {
        for (k, &j) in self.g.leaves[self.g.portals[i].dest].iter().enumerate() {
            if !has(might, j) {
                continue;
            }
            set(vis, j);
            let next: Bits = might
                .iter()
                .zip(self.portal_mask(j))
                .zip(&passages[i][k])
                .map(|((a, b), c)| a & b & c)
                .collect();
            if next.iter().zip(vis.iter()).any(|(m, v)| m & !v != 0) {
                self.recursive_passage_flow(j, &next, passages, vis);
            }
        }
    }
    /// `RecursiveLeafFlow`.
    fn recursive_leaf_flow(
        &self,
        i: usize,
        src: &[Vec3],
        pass: Option<&[Vec3]>,
        might: &[u64],
        vis: &mut Bits,
    ) {
        let mut forward = vec![];
        let mut reverse = vec![];
        for &j in &self.g.leaves[self.g.portals[i].dest] {
            if !has(might, j) {
                continue;
            }
            let next: Bits = might
                .iter()
                .zip(self.portal_mask(j))
                .map(|(a, b)| a & b)
                .collect();
            if has(vis, j) && next.iter().zip(vis.iter()).all(|(m, v)| m & !v == 0) {
                continue;
            }
            if let Some((s, w)) =
                self.clip_portal(&self.g.portals[j], src, pass, &mut forward, &mut reverse)
            {
                set(vis, j);
                self.recursive_leaf_flow(j, &s, Some(&w), &next, vis);
            }
        }
    }
    /// `RecursivePassagePortalFlow`.
    fn recursive_passage_portal_flow(
        &self,
        i: usize,
        src: &[Vec3],
        pass: Option<&[Vec3]>,
        might: &[u64],
        passages: &[Vec<Bits>],
        vis: &mut Bits,
    ) {
        let mut forward = vec![];
        let mut reverse = vec![];
        for (k, &j) in self.g.leaves[self.g.portals[i].dest].iter().enumerate() {
            if !has(might, j) {
                continue;
            }
            let next: Bits = might
                .iter()
                .zip(self.portal_mask(j))
                .zip(&passages[i][k])
                .map(|((a, b), c)| a & b & c)
                .collect();
            if has(vis, j) && next.iter().zip(vis.iter()).all(|(m, v)| m & !v == 0) {
                continue;
            }
            if let Some((s, w)) =
                self.clip_portal(&self.g.portals[j], src, pass, &mut forward, &mut reverse)
            {
                set(vis, j);
                self.recursive_passage_portal_flow(j, &s, Some(&w), &next, passages, vis);
            }
        }
    }
    fn clip_portal<'a>(
        &self,
        p: &'a Portal,
        src: &'a [Vec3],
        pass: Option<&[Vec3]>,
        forward: &mut Vec<Plane>,
        reverse: &mut Vec<Plane>,
    ) -> Option<(Cow<'a, [Vec3]>, Cow<'a, [Vec3]>)> {
        let base = &self.g.portals[self.base];

        let d = base.plane.distance(p.center);
        if d < -p.radius {
            return None;
        }
        let mut w = Cow::Borrowed(p.w.as_slice());
        if d <= p.radius {
            let Some(v) = chop(w, base.plane) else {
                return None;
            };
            w = v;
        }
        let d = p.plane.distance(base.center);
        if d > base.radius {
            return None;
        }
        let mut s = Cow::Borrowed(src);
        if d >= -base.radius {
            let Some(v) = chop(s, p.plane.flipped()) else {
                return None;
            };
            s = v;
        }
        if let Some(pass) = pass {
            let Some(v) = clip(src, pass, w, p, false, forward) else {
                return None;
            };
            let Some(v) = clip(pass, src, v, p, true, reverse) else {
                return None;
            };
            w = v;
        }
        Some((s, w))
    }
}
