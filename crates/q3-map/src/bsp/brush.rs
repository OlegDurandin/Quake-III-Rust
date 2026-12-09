//! Port of q3map/brush.c: brush windings and bounds, splitting brushes by
//! planes, and filtering brushes into the BSP tree.
//!
//! `AllocBrush`/`FreeBrush`/`CopyBrush` are Rust allocation and `clone`;
//! the `c_active_brushes`/`c_nodes` counters (never printed) are dropped,
//! and so are the debugging-only `DrawBrushList`, `WriteBrushList` and
//! `PrintBrush`.

use super::fp::{dot, fmadd};
use super::winding::{base_winding_for_plane, chop_opt, clip_winding_epsilon, winding_area};
use super::{Brush, Bsp, PLANENUM_LEAF, Plane, Side, Tree};
use crate::bspfile::surfaceflags::CONTENTS_AREAPORTAL;
use crate::cmdlib::Result;
use crate::mathlib::{Vec3, add_point_to_bounds, clear_bounds};
use crate::polylib::{MAX_WORLD_COORD, MIN_WORLD_COORD, Winding};
use crate::{printf, qprintf};

/// `PSIDE_FRONT`.
pub const PSIDE_FRONT: i32 = 1;
/// `PSIDE_BACK`.
pub const PSIDE_BACK: i32 = 2;
/// `PSIDE_BOTH`.
pub const PSIDE_BOTH: i32 = PSIDE_FRONT | PSIDE_BACK;
/// `PSIDE_FACING`.
pub const PSIDE_FACING: i32 = 4;

/// `EDGE_LENGTH` of `WindingIsTiny`.
const EDGE_LENGTH: f64 = 0.2;

/// `BoundBrush`: mins/maxs from the windings; `false` if the brush does
/// not enclose a valid volume.
pub fn bound_brush(b: &mut Brush) -> bool {
    let (mut mins, mut maxs) = clear_bounds();
    for s in &b.sides {
        if let Some(w) = &s.winding {
            for p in &w.p {
                add_point_to_bounds(*p, &mut mins, &mut maxs);
            }
        }
    }
    b.mins = mins;
    b.maxs = maxs;
    for i in 0..3 {
        if mins[i] < MIN_WORLD_COORD as f32 || maxs[i] > MAX_WORLD_COORD as f32 || mins[i] >= maxs[i] {
            return false;
        }
    }
    true
}

/// `WindingIsTiny`: `true` if the winding would be crunched out of
/// existence by the vertex snapping.
pub fn winding_is_tiny(w: &Winding) -> bool {
    let n = w.p.len();
    let mut edges = 0;
    for i in 0..n {
        let j = if i == n - 1 { 0 } else { i + 1 };
        let delta = w.p[j] - w.p[i];
        // `vec_t len = VectorLength(delta)`
        let len = super::fp::vector_length(delta) as f32;
        if f64::from(len) > EDGE_LENGTH {
            edges += 1;
            if edges == 3 {
                return false;
            }
        }
    }
    true
}

/// `WindingIsHuge`: `true` if the winding still has a point of the base
/// winding for its plane.
pub fn winding_is_huge(w: &Winding) -> bool {
    w.p.iter().any(|p| {
        (0..3).any(|j| p[j] <= MIN_WORLD_COORD as f32 || p[j] >= MAX_WORLD_COORD as f32)
    })
}

/// `BrushMostlyOnSide`.
fn brush_most_on_side(b: &Brush, plane: &Plane) -> i32 {
    let mut max = 0.0f32;
    let mut side = PSIDE_FRONT;
    for s in &b.sides {
        let Some(w) = &s.winding else { continue };
        for p in &w.p {
            let d = dot(*p, plane.normal) - plane.dist;
            if d > max {
                max = d;
                side = PSIDE_FRONT;
            }
            if -d > max {
                max = -d;
                side = PSIDE_BACK;
            }
        }
    }
    side
}

impl Bsp {
    /// `CreateBrushWindings`: base windings for the sides (bevels get none)
    /// and the brush bounds; `false` if the brush encloses no valid volume.
    pub fn create_brush_windings(&self, b: &mut Brush) -> Result<bool> {
        let n = b.sides.len();
        for i in 0..n {
            // don't create a winding for a bevel
            if b.sides[i].bevel {
                continue;
            }
            let pi = b.sides[i].planenum;
            let plane = &self.planes[pi as usize];
            let mut w = Some(base_winding_for_plane(plane.normal, plane.dist)?);
            for j in 0..n {
                if w.is_none() {
                    break;
                }
                if i == j {
                    continue;
                }
                let s = &b.sides[j];
                if s.planenum == (pi ^ 1) {
                    continue; // back side clipaway
                }
                if s.bevel || s.back_side {
                    continue;
                }
                let plane = &self.planes[(s.planenum ^ 1) as usize];
                w = chop_opt(w, plane.normal, plane.dist, 0.0)?;
            }
            b.sides[i].winding = w;
        }
        Ok(bound_brush(b))
    }

    /// `BrushFromBounds`: a new axial brush.
    pub fn brush_from_bounds(&mut self, mins: Vec3, maxs: Vec3) -> Result<Brush> {
        let mut b = Brush {
            sides: vec![Side::default(); 6],
            ..Default::default()
        };
        for i in 0..3 {
            let mut normal = Vec3::ZERO;
            normal[i] = 1.0;
            b.sides[i].planenum = self.find_float_plane_v(normal, maxs[i])?;
            normal[i] = -1.0;
            b.sides[3 + i].planenum = self.find_float_plane_v(normal, -mins[i])?;
        }
        self.create_brush_windings(&mut b)?;
        Ok(b)
    }

    /// `BrushVolume`.
    pub fn brush_volume(&self, b: &Brush) -> f32 {
        // grab the first valid point as the corner
        let Some(first) = b.sides.iter().position(|s| s.winding.is_some()) else {
            return 0.0;
        };
        let corner = b.sides[first].winding.as_ref().unwrap().p[0];
        // make tetrahedrons to all other faces
        let mut volume = 0.0f32;
        for s in &b.sides[first..] {
            let Some(w) = &s.winding else { continue };
            let plane = &self.planes[s.planenum as usize];
            let d = -(dot(corner, plane.normal) - plane.dist);
            let area = winding_area(w);
            volume = fmadd(d, area, volume);
        }
        volume / 3.0
    }

    /// `WriteBspBrushMap`: the brushes as a .map with `notexture` faces.
    pub fn write_bsp_brush_map(&self, name: &str, list: &[usize]) -> Result<()> {
        use std::fmt::Write;
        printf!("writing {}\n", name);
        let mut f = String::from("{\n\"classname\" \"worldspawn\"\n");
        for &bi in list {
            f.push_str("{\n");
            for s in &self.brushes[bi].sides {
                let plane = &self.planes[s.planenum as usize];
                let w = base_winding_for_plane(plane.normal, plane.dist)?;
                for p in &w.p[..3] {
                    let _ = write!(f, "( {} {} {} ) ", p[0] as i32, p[1] as i32, p[2] as i32);
                }
                f.push_str("notexture 0 0 0 1 1\n");
            }
            f.push_str("}\n");
        }
        f.push_str("}\n");
        std::fs::write(name, f).map_err(|e| crate::Error(format!("Can't write {name}: {e}")))?;
        Ok(())
    }

    /// `SplitBrush`: `(front, back)`; the original is left unchanged.
    pub fn split_brush(&self, brush: &Brush, planenum: i32) -> Result<(Option<Brush>, Option<Brush>)> {
        let plane = &self.planes[planenum as usize];

        // check all points
        let mut d_front = 0.0f32;
        let mut d_back = 0.0f32;
        for s in &brush.sides {
            let Some(w) = &s.winding else { continue };
            for p in &w.p {
                let d = dot(*p, plane.normal) - plane.dist;
                if d > 0.0 && d > d_front {
                    d_front = d;
                }
                if d < 0.0 && d < d_back {
                    d_back = d;
                }
            }
        }
        if f64::from(d_front) < 0.1 {
            // only on back
            return Ok((None, Some(brush.clone())));
        }
        if f64::from(d_back) > -0.1 {
            // only on front
            return Ok((Some(brush.clone()), None));
        }

        // create a new winding from the split plane
        let mut w = Some(base_winding_for_plane(plane.normal, plane.dist)?);
        for s in &brush.sides {
            if w.is_none() {
                break;
            }
            if s.back_side {
                continue; // fake back-sided polygons never split
            }
            let plane2 = &self.planes[(s.planenum ^ 1) as usize];
            w = chop_opt(w, plane2.normal, plane2.dist, 0.0)?;
        }

        let midwinding = match w {
            Some(w) if !winding_is_tiny(&w) => w,
            _ => {
                // the brush isn't really split
                let side = brush_most_on_side(brush, plane);
                if side == PSIDE_FRONT {
                    return Ok((Some(brush.clone()), None));
                }
                if side == PSIDE_BACK {
                    return Ok((None, Some(brush.clone())));
                }
                return Ok((None, None));
            }
        };
        if winding_is_huge(&midwinding) {
            qprintf!("WARNING: huge winding\n");
        }

        // split it for real
        let mut b: [Option<Brush>; 2] = std::array::from_fn(|_| {
            Some(Brush {
                sides: Vec::with_capacity(brush.sides.len() + 1),
                original: brush.original,
                ..brush_header(brush)
            })
        });

        // split all the current windings
        for s in &brush.sides {
            let Some(w) = &s.winding else { continue };
            let (f, bk) = clip_winding_epsilon(w, plane.normal, plane.dist, 0.0)?;
            for (j, cw) in [f, bk].into_iter().enumerate() {
                let Some(cw) = cw else { continue };
                let mut cs = s.clone();
                cs.winding = Some(cw);
                b[j].as_mut().unwrap().sides.push(cs);
            }
        }

        // see if we have valid polygons on both sides
        for bi in b.iter_mut() {
            let x = bi.as_mut().unwrap();
            bound_brush(x);
            let mut j = 0;
            while j < 3 {
                if x.mins[j] < MIN_WORLD_COORD as f32 || x.maxs[j] > MAX_WORLD_COORD as f32 {
                    qprintf!("bogus brush after clip\n");
                    break;
                }
                j += 1;
            }
            if x.sides.len() < 3 || j < 3 {
                *bi = None;
            }
        }

        if !(b[0].is_some() && b[1].is_some()) {
            if b[0].is_none() && b[1].is_none() {
                qprintf!("split removed brush\n");
            } else {
                qprintf!("split not on both sides\n");
            }
            let front = b[0].as_ref().map(|_| brush.clone());
            let back = b[1].as_ref().map(|_| brush.clone());
            return Ok((front, back));
        }

        // add the midwinding to both sides
        for (i, bi) in b.iter_mut().enumerate() {
            bi.as_mut().unwrap().sides.push(Side {
                planenum: planenum ^ i as i32 ^ 1,
                shader: None,
                winding: Some(midwinding.clone()),
                ..Default::default()
            });
        }

        for bi in b.iter_mut() {
            let v1 = self.brush_volume(bi.as_ref().unwrap());
            if f64::from(v1) < 1.0 {
                *bi = None;
            }
        }
        let [front, back] = b;
        Ok((front, back))
    }

    /// `FilterBrushIntoTree_r`: the number of leafs the brush fragments
    /// ended in.
    pub fn filter_brush_into_tree_r(&self, b: Option<Brush>, tree: &mut Tree, node: usize) -> Result<i32> {
        let Some(b) = b else { return Ok(0) };

        // add it to the leaf list
        if tree.nodes[node].planenum == PLANENUM_LEAF {
            let n = &mut tree.nodes[node];
            // classify the leaf by the structural brush
            if !b.detail {
                if b.opaque {
                    n.opaque = true;
                    n.areaportal = false;
                } else if (b.contents & CONTENTS_AREAPORTAL) != 0 && !n.opaque {
                    n.areaportal = true;
                }
            }
            n.brushlist.push_front(b);
            return Ok(1);
        }

        // split it by the node plane
        let (front, back) = self.split_brush(&b, tree.nodes[node].planenum)?;
        drop(b);
        let [c0, c1] = tree.nodes[node].children;
        let mut c = self.filter_brush_into_tree_r(front, tree, c0)?;
        c += self.filter_brush_into_tree_r(back, tree, c1)?;
        Ok(c)
    }

    /// `FilterDetailBrushesIntoTree` (`detail == true`) and
    /// `FilterStructuralBrushesIntoTree` (`detail == false`): fragments
    /// the entity's brushes of that kind into the leafs (marking leafs
    /// opaque/areaportal for structural ones) and marks the sides of the
    /// brushes that reached a leaf visible.
    pub fn filter_brushes_into_tree(&mut self, e: usize, tree: &mut Tree, detail: bool) -> Result<()> {
        if detail {
            qprintf!("----- FilterDetailBrushesIntoTree -----\n");
        } else {
            qprintf!("----- FilterStructuralBrushesIntoTree -----\n");
        }
        let mut c_unique = 0;
        let mut c_clusters = 0;
        let list: Vec<usize> = self.entities[e].brushes.iter().copied().collect();
        for bi in list {
            if self.brushes[bi].detail != detail {
                continue;
            }
            c_unique += 1;
            let newb = self.brushes[bi].clone();
            let r = self.filter_brush_into_tree_r(Some(newb), tree, tree.headnode)?;
            c_clusters += r;
            // mark all sides as visible so drawsurfs are created
            if r != 0 {
                for s in self.brushes[bi].sides.iter_mut() {
                    if s.winding.is_some() {
                        s.visible = true;
                    }
                }
            }
        }
        if detail {
            qprintf!("{:5} detail brushes\n", c_unique);
        } else {
            qprintf!("{:5} structural brushes\n", c_unique);
        }
        qprintf!("{:5} cluster references\n", c_clusters);
        Ok(())
    }
}

/// The non-side fields of a brush (`memcpy( b[i], brush, sizeof(
/// bspbrush_t ) - sizeof( brush->sides ) )`).
fn brush_header(b: &Brush) -> Brush {
    Brush {
        entitynum: b.entitynum,
        brushnum: b.brushnum,
        content_shader: b.content_shader,
        contents: b.contents,
        detail: b.detail,
        opaque: b.opaque,
        output_number: b.output_number,
        portalareas: b.portalareas,
        original: b.original,
        mins: b.mins,
        maxs: b.maxs,
        sides: Vec::new(),
    }
}
