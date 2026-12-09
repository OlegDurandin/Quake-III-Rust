//! bspc brush splitting and CSG. Lists are kept in C traversal order.
use super::winding::*;
use super::{
    brush::{Brush, Side},
    input::winding_is_tiny,
    planes::Planes,
};
use crate::{
    Result, Vec3,
    bsp::fp::dot,
    mathlib::{add_point_to_bounds, clear_bounds},
};
use q3_shared::surfaceflags::*;
use std::collections::VecDeque;
/// `BoundBrush`.
fn bound(b: &mut Brush) {
    (b.mins, b.maxs) = clear_bounds();
    for w in b.sides.iter().filter_map(|s| s.winding.as_ref()) {
        for &v in &w.p {
            add_point_to_bounds(v, &mut b.mins, &mut b.maxs)
        }
    }
}
/// `BrushVolume`.
fn volume(b: &Brush, ps: &Planes) -> f32 {
    let Some(corner) = b
        .sides
        .iter()
        .filter_map(|s| s.winding.as_ref())
        .find_map(|w| w.p.first())
        .copied()
    else {
        return 0.;
    };
    let mut total = 0.;
    for s in &b.sides {
        if let Some(w) = &s.winding {
            let p = ps.data[s.plane];
            total = (p.dist - dot(corner, p.normal)).mul_add(winding_area(w), total);
        }
    }
    total / 3.
}
/// `BrushMostlyOnSide`.
fn mostly_front(b: &Brush, n: Vec3, d: f32) -> bool {
    let mut far: f32 = 0.;
    for s in &b.sides {
        if let Some(w) = &s.winding {
            for &v in &w.p {
                let h = dot(v, n) - d;
                if h.abs() > far.abs() {
                    far = h;
                }
            }
        }
    }
    far >= 0.
}
/// `SplitBrush`.
/// Includes `CopyBrush`, `AllocBrush`.
pub(super) fn split(b: &Brush, plane: usize, ps: &Planes) -> Result<[Option<Brush>; 2]> {
    let p = ps.data[plane];
    let mut low = 0f32;
    let mut high = 0f32;
    for s in &b.sides {
        if let Some(w) = &s.winding {
            for &v in &w.p {
                let d = dot(v, p.normal) - p.dist;
                low = low.min(d);
                high = high.max(d);
            }
        }
    }
    if f64::from(high) < 0.2 {
        return Ok([None, Some(b.clone())]);
    }
    if f64::from(low) > -0.2 {
        return Ok([Some(b.clone()), None]);
    }
    let mut cut = Some(base_winding_for_plane(p.normal, p.dist)?);
    for s in &b.sides {
        let Some(w) = cut else { break };
        let q = ps.data[s.plane ^ 1];
        cut = chop_winding_in_place(w, q.normal, q.dist, 0.)?;
    }
    let Some(mid) = cut.filter(|w| !winding_is_tiny(w)) else {
        return Ok(if mostly_front(b, p.normal, p.dist) {
            [Some(b.clone()), None]
        } else {
            [None, Some(b.clone())]
        });
    };
    let mut halves: [Brush; 2] = std::array::from_fn(|_| Brush {
        contents: b.contents,
        model: b.model,
        entity: b.entity,
        presence: b.presence,
        ..Default::default()
    });
    for s in &b.sides {
        let Some(w) = &s.winding else { continue };
        let (f, r) = clip_winding_epsilon(w, p.normal, p.dist, 0.)?;
        for (h, part) in halves.iter_mut().zip([f, r]) {
            if let Some(w) = part {
                h.sides.push(Side {
                    winding: Some(w),
                    ..s.clone()
                })
            }
        }
    }
    for h in &mut halves {
        bound(h)
    }
    let valid = halves
        .each_ref()
        .map(|h| h.sides.len() >= 3 && (0..3).all(|k| h.mins[k] >= -65535. && h.maxs[k] <= 65535.));
    if valid != [true, true] {
        return Ok(valid.map(|yes| yes.then(|| b.clone())));
    }
    for (i, h) in halves.iter_mut().enumerate() {
        h.sides.push(Side {
            plane: plane ^ i ^ 1,
            node: true,
            winding: Some(mid.clone()),
            ..Default::default()
        })
    }
    Ok(halves.map(|h| (volume(&h, ps) >= 1.).then_some(h)))
}
/// `BrushesDisjoint`.
fn disjoint(a: &Brush, b: &Brush) -> bool {
    (0..3).any(|k| a.mins[k] >= b.maxs[k] || a.maxs[k] <= b.mins[k])
        || a.sides
            .iter()
            .any(|s| b.sides.iter().any(|t| s.plane == (t.plane ^ 1)))
}
/// `BrushGE`.
fn bites(a: &Brush, b: &Brush) -> bool {
    a.presence == b.presence
        && (a.contents & 0x20000000 == 0 || b.contents & 0x20000000 != 0)
        && (a.contents & CONTENTS_DETAIL == 0 || b.contents & CONTENTS_DETAIL != 0)
        && a.contents & CONTENTS_SOLID != 0
}
/// `SubtractBrush`. None means the input didn't intersect.
fn subtract(a: &Brush, b: &Brush, ps: &Planes) -> Result<Option<Vec<Brush>>> {
    let mut inside = a.clone();
    let mut outside = vec![];
    for s in &b.sides {
        let [front, back] = split(&inside, s.plane, ps)?;
        let Some(back) = back else { return Ok(None) };
        inside = back;
        if let Some(f) = front {
            outside.push(f);
        }
    }
    outside.reverse();
    Ok(Some(outside))
}
/// `ChopBrushes`. CullList reverses the unfinished list after each accepted cut.
/// Includes `CullList`, `AddBrushListToTail`.
pub(super) fn chop(brushes: Vec<Brush>, ps: &Planes) -> Result<Vec<Brush>> {
    let mut queue = VecDeque::from(brushes);
    let mut keep = vec![];
    'next: while let Some(first) = queue.pop_front() {
        for j in 0..queue.len() {
            let other = &queue[j];
            if disjoint(&first, other) {
                continue;
            }
            let a = if bites(other, &first) {
                let Some(parts) = subtract(&first, other, ps)? else {
                    continue;
                };
                Some(parts)
            } else {
                None
            };
            let b = if a.as_ref().is_some_and(Vec::is_empty) {
                None
            } else if bites(&first, other) {
                let Some(parts) = subtract(other, &first, ps)? else {
                    continue;
                };
                Some(parts)
            } else {
                None
            };
            let ca = a.as_ref().map_or(usize::MAX, Vec::len);
            let cb = b.as_ref().map_or(usize::MAX, Vec::len);
            if ca > 1 && cb > 1 {
                continue;
            }
            if ca < cb {
                queue.extend(a.unwrap());
            } else {
                queue.remove(j);
                queue.push_front(first);
                queue.extend(b.unwrap());
            }
            queue.make_contiguous().reverse();
            continue 'next;
        }
        keep.push(first);
    }
    keep.reverse();
    Ok(keep)
}
