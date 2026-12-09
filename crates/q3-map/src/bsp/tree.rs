//! Port of q3map/tree.c. `FreeTree`, `FreeTree_r` and `FreeTreePortals_r`
//! are dropping the [`Tree`] (its arenas own the nodes, brush fragments and
//! portals).

use super::fp::dot;
use super::{Bsp, PLANENUM_LEAF, Tree};
use crate::mathlib::Vec3;
use crate::printf;

impl Bsp {
    /// `NodeForPoint`: the leaf containing `origin`.
    pub fn node_for_point(&self, tree: &Tree, mut node: usize, origin: Vec3) -> usize {
        while tree.nodes[node].planenum != PLANENUM_LEAF {
            let plane = &self.planes[tree.nodes[node].planenum as usize];
            let d = dot(origin, plane.normal) - plane.dist;
            node = if d >= 0.0 { tree.nodes[node].children[0] } else { tree.nodes[node].children[1] };
        }
        node
    }

    /// `PrintTree_r` (debugging).
    pub fn print_tree_r(&self, tree: &Tree, node: usize, depth: usize) {
        for _ in 0..depth {
            printf!("  ");
        }
        let n = &tree.nodes[node];
        if n.planenum == PLANENUM_LEAF {
            if n.brushlist.is_empty() {
                printf!("NULL\n");
            } else {
                for bb in n.brushlist.iter() {
                    printf!("{} ", self.brushes[bb.original].brushnum);
                }
                printf!("\n");
            }
            return;
        }
        let plane = &self.planes[n.planenum as usize];
        printf!(
            "#{} ({:5.2} {:5.2} {:5.2}):{:5.2}\n",
            n.planenum,
            plane.normal[0],
            plane.normal[1],
            plane.normal[2],
            plane.dist
        );
        self.print_tree_r(tree, n.children[0], depth + 1);
        self.print_tree_r(tree, n.children[1], depth + 1);
    }
}
