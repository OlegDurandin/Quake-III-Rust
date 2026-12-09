//! brushbsp.c and tree.c. Plane numbers index the map plane pairs.
use super::{
    brush::{Brush, Map, Side, make_windings},
    csg,
    planes::Planes,
};
use crate::{
    Result, Vec3,
    bsp::fp::dot,
    mathlib::{add_point_to_bounds, clear_bounds},
    threads::Threads,
};
use q3_botlib::aasfile::AasPlane;
use q3_shared::surfaceflags::*;
use std::{collections::HashSet, sync::Mutex};
#[derive(Default, Clone)]
pub(super) struct Node {
    pub alias: Option<usize>,
    pub branch: Option<(usize, [usize; 2])>,
    pub contents: i32,
    pub presence: i32,
    pub model: i32,
}
pub(super) struct Tree {
    pub nodes: Vec<Node>,
    pub bounds: [Vec3; 2],
}
/// `BrushFromBounds`.
/// Includes `CreateBrushWindings`.
fn box_brush(lo: Vec3, hi: Vec3, ps: &mut Planes) -> Result<Brush> {
    let mut b = Brush {
        sides: vec![Side::default(); 6],
        ..Default::default()
    };
    for k in 0..3 {
        let mut n = Vec3::ZERO;
        n[k] = 1.;
        b.sides[k].plane = ps.find(n, hi[k])?;
        b.sides[k + 3].plane = ps.find(-n, -lo[k])?;
    }
    make_windings(ps, &mut b)?;
    Ok(b)
}
/// `BoxOnPlaneSide`.
fn box_side(b: &Brush, p: AasPlane) -> u8 {
    let k = p.kind as usize;
    if k < 3 {
        return u8::from(f64::from(b.maxs[k]) > f64::from(p.dist) + 0.001)
            | (u8::from(f64::from(b.mins[k]) < f64::from(p.dist) - 0.001) << 1);
    }
    let v = |front| {
        Vec3(std::array::from_fn(|k| {
            if (p.normal[k] >= 0.) == front {
                b.maxs[k]
            } else {
                b.mins[k]
            }
        }))
    };
    u8::from(f64::from(dot(v(true), p.normal) - p.dist) >= 0.001)
        | (u8::from(f64::from(dot(v(false), p.normal) - p.dist) < 0.001) << 1)
}
/// `TestBrushToPlanenum`.
fn test_side(
    b: &Brush,
    id: usize,
    p: AasPlane,
    splits: &mut i32,
    eps: &mut i32,
    hint: &mut bool,
) -> u8 {
    *hint = false;
    let k = p.kind as usize;
    let d = f64::from(p.dist);
    let mut side = 0;
    if k < 3 {
        let (lo, hi) = (f64::from(b.mins[k]), f64::from(b.maxs[k]));
        if d + 0.001 < lo {
            return 1;
        }
        if d - 0.001 > hi {
            return 2;
        }
        if lo < d - 0.001 && hi > d + 0.001 {
            side = 3
        }
    }
    if side != 3 {
        for s in &b.sides {
            if s.plane == id {
                return 6;
            }
            if s.plane == (id ^ 1) {
                return 5;
            }
        }
        side = box_side(b, p);
        if side != 3 {
            return side;
        }
    }
    let (mut front, mut back) = (0f32, 0f32);
    for s in &b.sides {
        if s.node || !s.visible {
            continue;
        }
        let Some(w) = &s.winding else { continue };
        let (mut low, mut high) = (0f32, 0f32);
        for &v in &w.p {
            let d = dot(v, p.normal) - p.dist;
            low = low.min(d);
            high = high.max(d);
        }
        if f64::from(low) < -0.1 && f64::from(high) > 0.1 && s.surface & SURF_SKIP == 0 {
            *splits += 1;
            *hint |= s.surface & SURF_HINT != 0;
        }
        front = front.max(high);
        back = back.min(low);
    }
    if (front > 0. && front < 1.) || (back < 0. && back > -1.) {
        *eps += 1;
    }
    side
}
/// `SelectSplitSide`.
/// Includes `CheckPlaneAgainstParents`, `CheckPlaneAgainstVolume`.
fn select(bs: &[Brush], cell: &Brush, ps: &Planes) -> Result<Option<(usize, Vec<u8>)>> {
    let mut best = None;
    let mut score = -99999;
    let mut tested = HashSet::new();
    for curves in [false, true] {
        for s in bs.iter().flat_map(|b| &b.sides) {
            let id = s.plane & !1;
            if s.winding.is_none() || s.node || (!curves && s.curve) || !tested.insert(id) {
                continue;
            }
            // CheckPlaneAgainstParents aborts the C compiler here on several retail BSPs.
            // An existing boundary cannot subdivide the cell again. Try the next side.
            if cell.sides.iter().any(|side| side.plane >> 1 == id >> 1) {
                continue;
            }
            if csg::split(cell, id, ps)?.iter().any(Option::is_none) {
                continue;
            }
            let p = ps.data[id];
            let (mut splits, mut eps, mut hint) = (0, 0, false);
            let mut facing = 0;
            let mut balance = 0i32;
            let sides: Vec<_> = bs
                .iter()
                .map(|b| {
                    let v = test_side(b, id, p, &mut splits, &mut eps, &mut hint);
                    facing += i32::from(v & 4 != 0);
                    balance += i32::from(v & 1 != 0) - i32::from(v & 2 != 0);
                    v
                })
                .collect();
            let value =
                5 * facing - 5 * splits - balance.abs() + 5 * i32::from(p.kind < 3) - eps * 1000;
            if value > score && (!hint || s.surface & SURF_HINT != 0) {
                score = value;
                best = Some((id, sides))
            }
        }
        if best.is_some() {
            break;
        }
    }
    Ok(best)
}
/// `SplitBrushList`.
fn partition(bs: Vec<Brush>, sides: Vec<u8>, id: usize, ps: &Planes) -> Result<[Vec<Brush>; 2]> {
    let mut out = [vec![], vec![]];
    for (mut b, side) in bs.into_iter().zip(sides).rev() {
        if side == 3 {
            for (dest, part) in out.iter_mut().zip(csg::split(&b, id, ps)?) {
                dest.extend(part)
            }
        } else {
            if side & 4 != 0 {
                for s in &mut b.sides {
                    if s.plane & !1 == id {
                        s.node = true
                    }
                }
            }
            if side & 3 != 0 {
                out[usize::from(side & 1 == 0)].push(b)
            }
        }
    }
    Ok(out)
}
/// `LeafNode`.
fn leaf(bs: &[Brush], all: i32) -> Node {
    let mut n = Node::default();
    for b in bs {
        n.contents |= b.contents;
        n.presence |= b.presence;
        if b.model != 0 {
            n.model = b.model
        }
    }
    if n.presence != all {
        n.contents &= !CONTENTS_SOLID;
    }
    n
}
struct Work {
    idx: usize,
    cell: Brush,
    bs: Vec<Brush>,
}
enum Step {
    Leaf(Node),
    Branch(usize, [Brush; 2], [Vec<Brush>; 2]),
}
/// `BuildTreeThread`.
fn process(w: Work, ps: &Planes, all: i32) -> Result<(usize, Step)> {
    let step = if let Some((id, sides)) = select(&w.bs, &w.cell, ps)? {
        let [Some(f), Some(b)] = csg::split(&w.cell, id, ps)? else {
            unreachable!()
        };
        Step::Branch(id, [f, b], partition(w.bs, sides, id, ps)?)
    } else {
        Step::Leaf(leaf(&w.bs, all))
    };
    Ok((w.idx, step))
}
/// `BuildTree`. Workers consume front children immediately, and use the
/// selected stack or queue for deferred back children.
/// Includes `BrushBSP`, `AddNodeToQueue`, `AddNodeToStack`, `NextNodeFromList`, `RunThreadsOn`, `ThreadLock`, `ThreadUnlock`, `WaitForAllThreadsFinished`.
fn build_tree(
    root: Work,
    ps: &Planes,
    all: i32,
    threads: Threads,
    breadth: bool,
) -> Result<Vec<Node>> {
    use std::{collections::VecDeque, sync::Condvar};
    struct Queue {
        nodes: Vec<Node>,
        work: VecDeque<Work>,
        running: usize,
        error: Option<crate::Error>,
    }
    let queue = Mutex::new(Queue {
        nodes: vec![Node::default()],
        work: VecDeque::from([root]),
        running: 0,
        error: None,
    });
    let available = Condvar::new();
    threads.run_on(false, |_| {
        loop {
            let mut q = queue.lock().unwrap();
            while q.work.is_empty() && q.running != 0 && q.error.is_none() {
                q = available.wait(q).unwrap();
            }
            if q.error.is_some() {
                return;
            }
            let Some(job) = q.work.pop_front() else {
                return;
            };
            q.running += 1;
            drop(q);
            let result =
                std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| process(job, ps, all)));
            let mut q = queue.lock().unwrap();
            q.running -= 1;
            match result {
                Ok(Ok((idx, Step::Leaf(n)))) => q.nodes[idx] = n,
                Ok(Ok((idx, Step::Branch(id, [front, back], [f, b])))) => {
                    let next = q.nodes.len();
                    q.nodes[idx].branch = Some((id, [next, next + 1]));
                    q.nodes.extend([Node::default(), Node::default()]);
                    let later = Work {
                        idx: next + 1,
                        cell: back,
                        bs: b,
                    };
                    if breadth {
                        q.work.push_back(later)
                    } else {
                        q.work.push_front(later)
                    }
                    q.work.push_front(Work {
                        idx: next,
                        cell: front,
                        bs: f,
                    });
                }
                Ok(Err(e)) => q.error = Some(e),
                Err(payload) => {
                    q.error = Some(crate::Error("brush BSP worker panicked".into()));
                    available.notify_all();
                    drop(q);
                    std::panic::resume_unwind(payload)
                }
            }
            available.notify_all();
        }
    });
    let q = queue.into_inner().unwrap();
    if let Some(e) = q.error {
        Err(e)
    } else {
        Ok(q.nodes)
    }
}
/// `ProcessWorldBrushes`.
/// Includes `InitialBrushList`, `MakeBspBrushList`, `Tree_Alloc`.
pub(super) fn build(
    map: &mut Map,
    all: i32,
    threads: Threads,
    nocsg: bool,
    breadth: bool,
) -> Result<Tree> {
    let (mut lo, mut hi) = clear_bounds();
    let mut bs = std::mem::take(&mut map.brushes);
    bs.retain(|b| !b.sides.is_empty());
    for b in &bs {
        add_point_to_bounds(b.mins, &mut lo, &mut hi);
        add_point_to_bounds(b.maxs, &mut lo, &mut hi)
    }
    lo = lo - Vec3([8.; 3]);
    hi = hi + Vec3([8.; 3]);
    for k in 0..2 {
        let mut n = Vec3::ZERO;
        n[k] = 1.;
        map.planes.find(n, hi[k])?;
        map.planes.find(n, lo[k])?;
    }
    bs.reverse();
    if !nocsg {
        bs = csg::chop(bs, &map.planes)?;
    }
    let cell = box_brush(lo, hi, &mut map.planes)?;
    let nodes = build_tree(
        Work { idx: 0, bs, cell },
        &map.planes,
        all,
        threads,
        breadth,
    )?;
    Ok(Tree {
        nodes,
        bounds: [lo, hi],
    })
}
