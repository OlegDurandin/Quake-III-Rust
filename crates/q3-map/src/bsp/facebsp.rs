//! Port of q3map/facebsp.c: the BSP tree built from brush faces.

use super::winding::{clip_winding_epsilon, winding_on_plane_side};
use super::{Brush, Bsp, CLIP_EPSILON, CList, PLANENUM_LEAF, Tree};
use crate::bspfile::surfaceflags::SURF_HINT;
use crate::cmdlib::Result;
use crate::mathlib::{SIDE_BACK, SIDE_CROSS, SIDE_FRONT, Vec3, add_point_to_bounds};
use crate::polylib::Winding;
use crate::qprintf;

/// `BLOCK_SIZE`: nodes crossing a 1k block boundary are split there.
const BLOCK_SIZE: i32 = 1024;

/// `bspface_t`.
#[derive(Debug, Clone, Default)]
pub struct BspFace {
    pub planenum: i32,
    /// Added to the value calculation.
    pub priority: i32,
    pub checked: bool,
    pub hint: bool,
    pub w: Winding,
}

impl Bsp {
    /// `SelectSplitPlaneNum`: `(planenum, hintsplit)`, planenum -1 when
    /// there are no faces left.
    fn select_split_plane_num(&mut self, mins: Vec3, maxs: Vec3, list: &mut [BspFace]) -> Result<(i32, bool)> {
        // if it is crossing a 1k block boundary, force a split
        for i in 0..2 {
            let dist = (f64::from(BLOCK_SIZE)
                * (f64::from(mins[i] / BLOCK_SIZE as f32).floor() + 1.0)) as f32;
            if maxs[i] > dist {
                let mut normal = Vec3::ZERO;
                normal[i] = 1.0;
                let planenum = self.find_float_plane_v(normal, dist)?;
                return Ok((planenum, false));
            }
        }

        // pick one of the face planes
        let mut best_value = -99999;
        let mut best_split = 0usize;
        for f in list.iter_mut() {
            f.checked = false;
        }
        for si in 0..list.len() {
            if list[si].checked {
                continue;
            }
            let split_plane = list[si].planenum;
            let plane = self.planes[split_plane as usize];
            let mut splits = 0;
            let mut facing = 0;
            for check in list.iter_mut() {
                if check.planenum == split_plane {
                    facing += 1;
                    check.checked = true; // won't need to test this plane again
                    continue;
                }
                let side = winding_on_plane_side(&check.w, plane.normal, plane.dist);
                if side == SIDE_CROSS {
                    splits += 1;
                }
            }
            let mut value = 5 * facing - 5 * splits; // - abs(front-back);
            if plane.type_ < 3 {
                value += 5; // axial is better
            }
            value += list[si].priority; // prioritize hints higher
            if value > best_value {
                best_value = value;
                best_split = si;
            }
        }
        if best_value == -99999 {
            return Ok((-1, false));
        }
        Ok((list[best_split].planenum, list[best_split].hint))
    }

    /// `BuildFaceTree_r`. `list` is in C order (head first).
    fn build_face_tree_r(&mut self, tree: &mut Tree, node: usize, mut list: Vec<BspFace>, c_face_leafs: &mut i32) -> Result<()> {
        let (mins, maxs) = (tree.nodes[node].mins, tree.nodes[node].maxs);
        let (split_plane_num, hintsplit) = self.select_split_plane_num(mins, maxs, &mut list)?;
        // if we don't have any more faces, this is a node
        if split_plane_num == -1 {
            tree.nodes[node].planenum = PLANENUM_LEAF;
            *c_face_leafs += 1;
            return Ok(());
        }

        // partition the list
        tree.nodes[node].planenum = split_plane_num;
        tree.nodes[node].hint = hintsplit;
        let plane = self.planes[split_plane_num as usize];
        let mut child_lists: [CList<BspFace>; 2] = [CList::new(), CList::new()];
        for split in list {
            if split.planenum == split_plane_num {
                continue;
            }
            let side = winding_on_plane_side(&split.w, plane.normal, plane.dist);
            if side == SIDE_CROSS {
                let (front, back) =
                    clip_winding_epsilon(&split.w, plane.normal, plane.dist, (CLIP_EPSILON * 2.0) as f32)?;
                for (i, w) in [front, back].into_iter().enumerate() {
                    if let Some(w) = w {
                        child_lists[i].push_front(BspFace {
                            w,
                            planenum: split.planenum,
                            priority: split.priority,
                            hint: split.hint,
                            checked: false,
                        });
                    }
                }
            } else if side == SIDE_FRONT {
                child_lists[0].push_front(split);
            } else if side == SIDE_BACK {
                child_lists[1].push_front(split);
            }
            // SIDE_ON faces of another plane are dropped (as in C)
        }

        // recursively process children
        let mut children = [0usize; 2];
        for c in children.iter_mut() {
            *c = tree.alloc_node();
            let n = &mut tree.nodes[*c];
            n.parent = Some(node);
            n.mins = mins;
            n.maxs = maxs;
        }
        tree.nodes[node].children = children;
        for i in 0..3 {
            if plane.normal[i] == 1.0 {
                tree.nodes[children[0]].mins[i] = plane.dist;
                tree.nodes[children[1]].maxs[i] = plane.dist;
                break;
            }
        }
        let [mut l0, mut l1] = child_lists;
        self.build_face_tree_r(tree, children[0], l0.drain_c_order().collect(), c_face_leafs)?;
        self.build_face_tree_r(tree, children[1], l1.drain_c_order().collect(), c_face_leafs)?;
        Ok(())
    }

    /// `FaceBSP`: builds a tree from the faces (in C list order).
    pub fn face_bsp(&mut self, list: Vec<BspFace>) -> Result<Tree> {
        qprintf!("--- FaceBSP ---\n");
        let mut tree = Tree::new();
        let (mut mins, mut maxs) = (tree.mins, tree.maxs);
        for f in &list {
            for p in &f.w.p {
                add_point_to_bounds(*p, &mut mins, &mut maxs);
            }
        }
        tree.mins = mins;
        tree.maxs = maxs;
        qprintf!("{:5} faces\n", list.len());
        let head = tree.alloc_node();
        tree.headnode = head;
        tree.nodes[head].mins = mins;
        tree.nodes[head].maxs = maxs;
        let mut c_face_leafs = 0;
        self.build_face_tree_r(&mut tree, head, list, &mut c_face_leafs)?;
        qprintf!("{:5} leafs\n", c_face_leafs);
        Ok(tree)
    }

    /// `MakeStructuralBspFaceList` (`visible == false`: the side windings)
    /// and `MakeVisibleBspFaceList` (`visible == true`: the visible hulls)
    /// of the structural brushes `list` (indices, C order). Returns the
    /// faces in C list order.
    pub fn make_bsp_face_list(&self, list: &[usize], visible: bool) -> Vec<BspFace> {
        let mut flist = CList::new();
        for &bi in list {
            let b: &Brush = &self.brushes[bi];
            if b.detail {
                continue;
            }
            for s in &b.sides {
                let w = if visible { &s.visible_hull } else { &s.winding };
                let Some(w) = w else { continue };
                flist.push_front(BspFace {
                    w: w.clone(),
                    planenum: s.planenum & !1,
                    hint: (s.surface_flags & SURF_HINT) != 0,
                    ..Default::default()
                });
            }
        }
        flist.drain_c_order().collect()
    }
}
