//! Port of q3map/prtfile.c: cluster numbering and the `<map>.prt` portal
//! file q3map -vis reads (`PRT1`).

use super::fp::dot;
use super::winding::winding_plane;
use super::{Bsp, PLANENUM_LEAF, Tree};
use crate::cmdlib::{Error, Result};
use crate::mathlib::q_rint;
use crate::polylib::Winding;
use crate::{printf, qprintf};
use std::fmt::Write;

/// `PORTALFILE`.
const PORTALFILE: &str = "PRT1";

/// The counters of prtfile.c.
#[derive(Debug, Clone, Default)]
pub struct PrtStats {
    /// Clusters the player can be in.
    pub num_visclusters: i32,
    pub num_visportals: i32,
    pub num_solidfaces: i32,
}

/// `WriteFloat`: `%i` when within 0.001 of an integer, else `%f`.
fn write_float(f: &mut String, v: f32) {
    if f64::from((v - q_rint(v)).abs()) < 0.001 {
        let _ = write!(f, "{} ", q_rint(v) as i32);
    } else {
        let _ = write!(f, "{:.6} ", v);
    }
}

fn write_points<'a>(f: &mut String, pts: impl Iterator<Item = &'a crate::mathlib::Vec3>) {
    for p in pts {
        f.push('(');
        write_float(f, p[0]);
        write_float(f, p[1]);
        write_float(f, p[2]);
        f.push_str(") ");
    }
}

impl Bsp {
    /// `WritePortalFile_r`.
    fn write_portal_file_r(&self, tree: &Tree, node: usize, f: &mut String) -> Result<()> {
        let n = &tree.nodes[node];
        // decision node
        if n.planenum != PLANENUM_LEAF {
            self.write_portal_file_r(tree, n.children[0], f)?;
            return self.write_portal_file_r(tree, n.children[1], f);
        }
        if n.opaque {
            return Ok(());
        }
        for (pi, _) in tree.node_portals(node) {
            let p = &tree.portals[pi];
            let Some(w) = &p.winding else { continue };
            if p.nodes[0] != Some(node) {
                continue;
            }
            if !tree.portal_passable(pi)? {
                continue;
            }
            // write out to the file

            // sometimes planes get turned around when they are very near
            // the changeover point between different axis.  interpret the
            // plane the same way vis will, and flip the side orders if needed
            let (normal, _) = winding_plane(w);
            let c0 = tree.nodes[p.nodes[0].unwrap()].cluster;
            let c1 = tree.nodes[p.nodes[1].unwrap()].cluster;
            if f64::from(dot(p.plane.normal, normal)) < 0.99 {
                // backwards...
                let _ = write!(f, "{} {} {} ", w.p.len(), c1, c0);
            } else {
                let _ = write!(f, "{} {} {} ", w.p.len(), c0, c1);
            }
            f.push_str(if p.hint { "1 " } else { "0 " });
            write_points(f, w.p.iter());
            f.push('\n');
        }
        Ok(())
    }

    /// `WriteFaceFile_r`.
    fn write_face_file_r(&self, tree: &Tree, node: usize, f: &mut String) -> Result<()> {
        let n = &tree.nodes[node];
        // decision node
        if n.planenum != PLANENUM_LEAF {
            self.write_face_file_r(tree, n.children[0], f)?;
            return self.write_face_file_r(tree, n.children[1], f);
        }
        if n.opaque {
            return Ok(());
        }
        for (pi, _) in tree.node_portals(node) {
            let p = &tree.portals[pi];
            let Some(w) = &p.winding else { continue };
            if tree.portal_passable(pi)? {
                continue;
            }
            // write out to the file
            let w: &Winding = w;
            if p.nodes[0] == Some(node) {
                let c = tree.nodes[p.nodes[0].unwrap()].cluster;
                let _ = write!(f, "{} {} ", w.p.len(), c);
                write_points(f, w.p.iter());
            } else {
                let c = tree.nodes[p.nodes[1].unwrap()].cluster;
                let _ = write!(f, "{} {} ", w.p.len(), c);
                write_points(f, w.p.iter().rev());
            }
            f.push('\n');
        }
        Ok(())
    }

    /// `NumberLeafs_r`.
    fn number_leafs_r(&mut self, tree: &mut Tree, node: usize) -> Result<()> {
        if tree.nodes[node].planenum != PLANENUM_LEAF {
            // decision node
            tree.nodes[node].cluster = -99;
            let [c0, c1] = tree.nodes[node].children;
            self.number_leafs_r(tree, c0)?;
            return self.number_leafs_r(tree, c1);
        }
        tree.nodes[node].area = -1;
        if tree.nodes[node].opaque {
            // solid block, viewpoint never inside
            tree.nodes[node].cluster = -1;
            return Ok(());
        }
        tree.nodes[node].cluster = self.prt.num_visclusters;
        self.prt.num_visclusters += 1;

        // count the portals
        let mut p = tree.nodes[node].portals;
        while let Some(pi) = p {
            if tree.portals[pi].nodes[0] == Some(node) {
                // only write out from first leaf
                if tree.portal_passable(pi)? {
                    self.prt.num_visportals += 1;
                } else {
                    self.prt.num_solidfaces += 1;
                }
                p = tree.portals[pi].next[0];
            } else {
                if !tree.portal_passable(pi)? {
                    self.prt.num_solidfaces += 1;
                }
                p = tree.portals[pi].next[1];
            }
        }
        Ok(())
    }

    /// `NumberClusters`: sets the cluster of every leaf and counts the
    /// portals.
    pub fn number_clusters(&mut self, tree: &mut Tree) -> Result<()> {
        self.prt = PrtStats::default();
        qprintf!("--- NumberClusters ---\n");
        self.number_leafs_r(tree, tree.headnode)?;
        qprintf!("{:5} visclusters\n", self.prt.num_visclusters);
        qprintf!("{:5} visportals\n", self.prt.num_visportals);
        qprintf!("{:5} solidfaces\n", self.prt.num_solidfaces);
        Ok(())
    }

    /// `WritePortalFile`: `<source>.prt`.
    pub fn write_portal_file(&self, tree: &Tree) -> Result<()> {
        qprintf!("--- WritePortalFile ---\n");
        let filename = format!("{}.prt", self.source);
        printf!("writing {}\n", filename);
        let mut f = String::new();
        let _ = writeln!(f, "{PORTALFILE}");
        let _ = writeln!(f, "{}", self.prt.num_visclusters);
        let _ = writeln!(f, "{}", self.prt.num_visportals);
        let _ = writeln!(f, "{}", self.prt.num_solidfaces);
        self.write_portal_file_r(tree, tree.headnode, &mut f)?;
        self.write_face_file_r(tree, tree.headnode, &mut f)?;
        std::fs::write(&filename, f).map_err(|e| Error(format!("Error opening {filename}: {e}")))?;
        Ok(())
    }
}
