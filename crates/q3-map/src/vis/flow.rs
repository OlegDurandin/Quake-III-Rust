//! q3map/visflow.c
use super::*;

/// A winding can have up to 64 input points. C's scratch winding holds
/// at most 12 points, and an overflowing cut keeps the input intact.
struct Winding<'a> {
    original: &'a [Vec3],
    clipped: [Vec3; 12],
    len: usize,
}

impl<'a> Winding<'a> {
    fn new(original: &'a [Vec3]) -> Self {
        Self {
            original,
            clipped: [Vec3::ZERO; 12],
            len: 0,
        }
    }

    fn points(&self) -> &[Vec3] {
        if self.len == 0 {
            self.original
        } else {
            &self.clipped[..self.len]
        }
    }

    /// `VisChopWinding` / `PassageChopWinding`.
    fn chop(&mut self, plane: Plane) -> bool {
        // Four vertices are common in PRTs. A fixed bound lets the compiler
        // unroll classification and keeps its distance/side arrays small.
        match self.points().len() {
            4 => self.chop_points::<5>(plane),
            _ => self.chop_points::<65>(plane),
        }
    }

    /// Classification and edge loop of `VisChopWinding` / `PassageChopWinding`.
    #[inline(always)]
    fn chop_points<const N: usize>(&mut self, plane: Plane) -> bool {
        let w = self.points();
        let w = if N == 65 { w } else { &w[..N - 1] };
        let mut dist = [0.; N];
        let mut side = [0i8; N];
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
            return true;
        }
        if !front {
            return false;
        }
        let n = w.len();
        side[n] = side[0];
        dist[n] = dist[0];
        // Each input vertex emits at most one point and one crossing.
        // For four vertices the C overflow fallback is unreachable.
        let mut out = [Vec3::ZERO; 12];
        let mut count = 0;
        for (i, &p) in w.iter().enumerate() {
            if 2 * (N - 1) > out.len() && count == out.len() {
                return true;
            }
            if side[i] >= 0 {
                out[count] = p;
                count += 1;
            }
            if side[i] * side[i + 1] != -1 {
                continue;
            }
            if 2 * (N - 1) > out.len() && count == out.len() {
                return true;
            }
            let q = w[if i + 1 == n { 0 } else { i + 1 }];
            let t = dist[i] / (dist[i] - dist[i + 1]);
            out[count] = Vec3(std::array::from_fn(|j| match plane.n[j] {
                1. => plane.d,
                -1. => -plane.d,
                _ => t.mul_add(q[j] - p[j], p[j]),
            }));
            count += 1;
        }
        self.clipped = out;
        self.len = count;
        true
    }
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
fn clip(
    src: &[Vec3],
    pass: &[Vec3],
    w: &mut Winding<'_>,
    p: &Portal,
    flip: bool,
    cache: &mut Vec<Plane>,
) -> bool {
    if !cache.is_empty() {
        return cache.iter().all(|&pl| w.chop(pl));
    }
    let mut visible = true;
    separators(src, pass, flip, |pl| {
        cache.push(pl);
        let d = pl.distance(p.center);
        if d < -p.radius {
            visible = false;
        } else if d <= p.radius {
            visible = w.chop(pl);
        }
        visible
    });
    visible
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
                        let mut winding = Winding::new(&r.w);
                        if planes.iter().all(|&pl| winding.chop(pl)) {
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
// One scratch frame per active recursion depth. Plane lists live across
// siblings in the same leaf, including a partially generated first list.
#[derive(Default)]
struct Frame {
    next: Bits,
    forward: Vec<Plane>,
    reverse: Vec<Plane>,
}
impl Frame {
    /// `RecursivePassagePortalFlow` intersects three portal masks and checks
    /// for unseen bits in the same word loop.
    fn intersect(&mut self, might: &[u64], portal: &[u64], passage: &[u64], vis: &[u64]) -> bool {
        let mut more = 0;
        for ((((dst, &parent), &through_portal), &through_passage), &seen) in self
            .next
            .iter_mut()
            .zip(might)
            .zip(portal)
            .zip(passage)
            .zip(vis)
        {
            *dst = parent & through_portal & through_passage;
            more |= *dst & !seen;
        }
        more != 0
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
            vis,
            &mut Vec::new(),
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
                self.recursive_leaf_flow(j, s.points(), Some(w.points()), &next, vis);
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
        vis: &mut Bits,
        pool: &mut Vec<Frame>,
    ) {
        let mut frame = pool.pop().unwrap_or_default();
        frame.forward.clear();
        frame.reverse.clear();
        frame.next.resize(might.len(), 0);
        let passages = &self.passages.unwrap()[i];
        for (k, &j) in self.g.leaves[self.g.portals[i].dest].iter().enumerate() {
            if !has(might, j) {
                continue;
            }
            let more = frame.intersect(might, self.portal_mask(j), &passages[k], vis);
            if !more && has(vis, j) {
                continue;
            }
            if let Some((s, w)) = self.clip_portal(
                &self.g.portals[j],
                src,
                pass,
                &mut frame.forward,
                &mut frame.reverse,
            ) {
                set(vis, j);
                self.recursive_passage_portal_flow(
                    j,
                    s.points(),
                    Some(w.points()),
                    &frame.next,
                    vis,
                    pool,
                );
            }
        }
        pool.push(frame);
    }
    fn clip_portal<'a>(
        &self,
        p: &'a Portal,
        src: &'a [Vec3],
        pass: Option<&[Vec3]>,
        forward: &mut Vec<Plane>,
        reverse: &mut Vec<Plane>,
    ) -> Option<(Winding<'a>, Winding<'a>)> {
        let base = &self.g.portals[self.base];

        let d = base.plane.distance(p.center);
        if d < -p.radius {
            return None;
        }
        let mut w = Winding::new(&p.w);
        if d <= p.radius && !w.chop(base.plane) {
            return None;
        }
        let d = p.plane.distance(base.center);
        if d > base.radius {
            return None;
        }
        let mut s = Winding::new(src);
        if d >= -base.radius && !s.chop(p.plane.flipped()) {
            return None;
        }
        if let Some(pass) = pass {
            if !clip(src, pass, &mut w, p, false, forward)
                || !clip(pass, src, &mut w, p, true, reverse)
            {
                return None;
            }
        }
        Some((s, w))
    }
}

#[test]
fn quad_chop_matches_general_path() {
    let points = [
        Vec3([-2., -2., 0.]),
        Vec3([2., -2., 0.]),
        Vec3([2., 2., 0.]),
        Vec3([-2., 2., 0.]),
    ];
    for n in [Vec3([1., 0., 0.]), Vec3([0.6, 0.8, 0.])] {
        for d in [-5., -2., -0.1, 0., 0.1, 2., 5.] {
            let plane = Plane { n, d };
            let mut quad = Winding::new(&points);
            let mut general = Winding::new(&points);
            assert_eq!(quad.chop(plane), general.chop_points::<65>(plane));
            for (p, q) in quad.points().iter().zip(general.points()) {
                assert_eq!(p.0.map(f32::to_bits), q.0.map(f32::to_bits));
            }
            assert_eq!(quad.points().len(), general.points().len());
        }
    }
}

#[test]
fn overflowing_chop_retains_input() {
    let points: [Vec3; 64] = std::array::from_fn(|i| {
        let angle = std::f32::consts::TAU * i as f32 / 64.;
        Vec3([100. * angle.cos(), 100. * angle.sin(), 0.])
    });
    let mut winding = Winding::new(&points);
    assert!(winding.chop(Plane {
        n: Vec3([1., 0., 0.]),
        d: 0.
    }));
    assert_eq!(winding.points(), points);
}
