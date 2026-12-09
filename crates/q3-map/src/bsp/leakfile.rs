//! Port of q3map/leakfile.c: the `<map>.lin` point file (the shortest
//! portal chain from the outside leaf to an occupied leaf) that editors
//! load to show a leak.

use super::winding::winding_center;
use super::{Bsp, Tree};
use crate::cmdlib::{Error, Result};
use crate::qprintf;

impl Bsp {
    /// `LeakFile`: writes `<source>.lin` when the outside node was reached.
    pub fn leak_file(&self, tree: &Tree) -> Result<()> {
        use std::fmt::Write;
        if tree.nodes[tree.outside_node].occupied == 0 {
            return Ok(());
        }
        qprintf!("--- LeakFile ---\n");

        // write the points to the file
        let filename = format!("{}.lin", self.source);
        let mut lines = String::new();
        let mut count = 0;
        let mut node = tree.outside_node;
        while tree.nodes[node].occupied > 1 {
            // find the best portal exit
            let mut next = tree.nodes[node].occupied;
            let mut nextportal = None;
            let mut nextnode = node;
            let mut p = tree.nodes[node].portals;
            while let Some(pi) = p {
                let portal = &tree.portals[pi];
                let s = usize::from(portal.nodes[0] == Some(node));
                let other = portal.nodes[s].unwrap();
                let occ = tree.nodes[other].occupied;
                if occ != 0 && occ < next {
                    nextportal = Some(pi);
                    nextnode = other;
                    next = occ;
                }
                p = portal.next[1 - s];
            }
            let Some(np) = nextportal else {
                return Err(Error::new("LeakFile: no portal leads closer to the occupant"));
            };
            node = nextnode;
            let mid = winding_center(tree.portals[np].winding.as_ref().unwrap());
            let _ = writeln!(lines, "{:.6} {:.6} {:.6}", mid[0], mid[1], mid[2]);
            count += 1;
        }
        // add the occupant center
        let occupant = tree.nodes[node].occupant.ok_or_else(|| Error::new("LeakFile: leaf without occupant"))?;
        let mid = self.entities[occupant].ent.vector_for_key("origin");
        let _ = writeln!(lines, "{:.6} {:.6} {:.6}", mid[0], mid[1], mid[2]);
        qprintf!("{:5} point linefile\n", count + 1);

        std::fs::write(&filename, lines).map_err(|e| Error(format!("Couldn't open {filename}: {e}")))?;
        Ok(())
    }
}
