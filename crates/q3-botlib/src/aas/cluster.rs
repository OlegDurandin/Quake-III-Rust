//! Area clustering: splitting the areas into clusters separated by portal
//! areas, so routing can work per cluster.
//!
//! Port of `code/botlib/be_aas_cluster.c`. Retail `.aas` files ship with
//! clusters, so [`AasWorld::init_clustering`] normally returns at once; it
//! only runs for files without clusters or when the `forceclustering` or
//! `forcereachability` libvar is set.
//!
//! A cluster is flooded through the reachabilities from a seed area and
//! stops at areas with `AREACONTENTS_CLUSTERPORTAL`. Every portal must
//! separate exactly two clusters; a portal that doesn't loses its portal
//! flag and the clustering starts over. Candidate portals are found
//! automatically (narrow passages between two parallel planes, see
//! [`AasWorld::check_area_for_possible_portals`]) on top of the portals
//! forced by the map.
//!
//! The C `Log_Write` diagnostics (written to the bot log file) are left
//! out.

use super::*;
use crate::libvar::LibVars;
use crate::{bot_print, BotImport, PRT_FATAL, PRT_MESSAGE};

pub const AAS_MAX_PORTALS: usize = 65536;
pub const AAS_MAX_PORTALINDEXSIZE: usize = 65536;
pub const AAS_MAX_CLUSTERS: usize = 65536;
/// Most areas grouped into one candidate portal (`MAX_PORTALAREAS`).
pub const MAX_PORTALAREAS: usize = 1024;

/// Flood clusters only through reachabilities, not area faces
/// (`nofaceflood`, always true in C).
const NOFACEFLOOD: bool = true;

impl AasWorld {
    fn c_numareas(&self) -> i32 {
        self.areas.len() as i32
    }

    fn c_face(&self, area: &AasArea, i: i32) -> (i32, AasFace) {
        let facenum = self.faceindex[(area.firstface + i) as usize].abs();
        (facenum, self.faces[facenum as usize])
    }

    /// `AAS_RemoveClusterAreas`: clears the cluster of every area.
    pub fn remove_cluster_areas(&mut self) {
        for s in self.areasettings.iter_mut().skip(1) {
            s.cluster = 0;
        }
    }

    /// `AAS_ClearCluster`: clears the cluster of the areas in one cluster.
    pub fn clear_cluster(&mut self, clusternum: i32) {
        for s in self.areasettings.iter_mut().skip(1) {
            if s.cluster == clusternum {
                s.cluster = 0;
            }
        }
    }

    /// `AAS_RemovePortalsClusterReference`: removes a cluster from the
    /// portals.
    pub fn remove_portals_cluster_reference(&mut self, clusternum: i32) {
        for p in self.portals.iter_mut().skip(1) {
            if p.frontcluster == clusternum {
                p.frontcluster = 0;
            }
            if p.backcluster == clusternum {
                p.backcluster = 0;
            }
        }
    }

    /// `AAS_UpdatePortal`: the flood of `clusternum` reached the portal
    /// area `areanum`: records the cluster on the portal and the portal in
    /// the cluster. A portal touching a third cluster loses its portal
    /// flag and false is returned.
    pub fn update_portal(&mut self, areanum: i32, clusternum: i32) -> bool {
        let Some(portalnum) = (1..self.portals.len()).find(|&p| self.portals[p].areanum == areanum) else {
            bot_print!(PRT_FATAL, "no portal of area {}\n", areanum);
            return true;
        };
        let portal = &mut self.portals[portalnum];
        // already done
        if portal.frontcluster == clusternum || portal.backcluster == clusternum {
            return true;
        }
        if portal.frontcluster == 0 {
            portal.frontcluster = clusternum;
        } else if portal.backcluster == 0 {
            portal.backcluster = clusternum;
        } else {
            // a third cluster: not a usable portal
            self.areasettings[areanum as usize].contents &= !AREACONTENTS_CLUSTERPORTAL;
            return false;
        }
        if self.portalindex.len() >= AAS_MAX_PORTALINDEXSIZE {
            bot_print!(PRT_FATAL, "AAS_MAX_PORTALINDEXSIZE\n");
            return true;
        }
        // portal areas store the negative portal number as cluster
        self.areasettings[areanum as usize].cluster = -(portalnum as i32);
        // the clusters are flooded one at a time, so the cluster's portal
        // list is always at the end of the index
        let cluster = &mut self.clusters[clusternum as usize];
        let idx = (cluster.firstportal + cluster.numportals) as usize;
        cluster.numportals += 1;
        if idx >= self.portalindex.len() {
            self.portalindex.resize(idx + 1, 0);
        }
        self.portalindex[idx] = portalnum as i32;
        true
    }

    /// `AAS_FloodClusterAreas_r`: adds `areanum` and everything reachable
    /// from it (up to portals) to the cluster. False if the flood runs
    /// into another cluster (a reachability going one way between two
    /// clusters) or a bad portal.
    pub fn flood_cluster_areas_r(&mut self, areanum: i32, clusternum: i32) -> bool {
        if areanum <= 0 || areanum >= self.c_numareas() {
            bot_print!(PRT_FATAL, "AAS_FloodClusterAreas_r: areanum out of range\n");
            return false;
        }
        let cluster = self.areasettings[areanum as usize].cluster;
        if cluster > 0 {
            if cluster == clusternum {
                return true;
            }
            bot_print!(PRT_FATAL, "cluster {} touched cluster {} at area {}\n", clusternum, cluster, areanum);
            return false;
        }
        // portal areas aren't part of the cluster
        if self.areasettings[areanum as usize].contents & AREACONTENTS_CLUSTERPORTAL != 0 {
            return self.update_portal(areanum, clusternum);
        }
        self.areasettings[areanum as usize].cluster = clusternum;
        self.areasettings[areanum as usize].clusterareanum = self.clusters[clusternum as usize].numareas;
        self.clusters[clusternum as usize].numareas += 1;

        let area = self.areas[areanum as usize];
        if !NOFACEFLOOD {
            for i in 0..area.numfaces {
                let (_, face) = self.c_face(&area, i);
                let other = if face.frontarea == areanum { face.backarea } else { face.frontarea };
                if other != 0 && !self.flood_cluster_areas_r(other, clusternum) {
                    return false;
                }
            }
        }
        let s = self.areasettings[areanum as usize];
        for i in 0..s.numreachableareas {
            let other = self.reachability[(s.firstreachablearea + i) as usize].areanum;
            if other == 0 {
                continue;
            }
            if !self.flood_cluster_areas_r(other, clusternum) {
                return false;
            }
        }
        true
    }

    /// `AAS_FloodClusterAreasUsingReachabilities`: also adds the areas
    /// without a cluster that have a reachability into a clustered area
    /// (reachabilities that only go one way into the cluster), restarting
    /// the scan after each one.
    pub fn flood_cluster_areas_using_reachabilities(&mut self, clusternum: i32) -> bool {
        let mut i = 1;
        while i < self.c_numareas() {
            let s = self.areasettings[i as usize];
            if s.cluster == 0 && s.contents & AREACONTENTS_CLUSTERPORTAL == 0 {
                for j in 0..s.numreachableareas {
                    let areanum = self.reachability[(s.firstreachablearea + j) as usize].areanum;
                    let other = self.areasettings[areanum as usize];
                    if other.contents & AREACONTENTS_CLUSTERPORTAL != 0 {
                        continue;
                    }
                    if other.cluster != 0 {
                        if !self.flood_cluster_areas_r(i, clusternum) {
                            return false;
                        }
                        // start over (the loop increment makes this 1)
                        i = 0;
                        break;
                    }
                }
            }
            i += 1;
        }
        true
    }

    /// `AAS_NumberClusterPortals`: gives the cluster's portals area numbers
    /// within the cluster, after its areas (unused; superseded by
    /// [`Self::number_cluster_areas`]).
    pub fn number_cluster_portals(&mut self, clusternum: i32) {
        let cluster = self.clusters[clusternum as usize];
        let mut numareas = cluster.numareas;
        for i in 0..cluster.numportals {
            let portalnum = self.portalindex[(cluster.firstportal + i) as usize];
            let portal = &mut self.portals[portalnum as usize];
            let side = if portal.frontcluster == clusternum { 0 } else { 1 };
            portal.clusterareanum[side] = numareas;
            numareas += 1;
        }
        self.clusters[clusternum as usize].numareas = numareas;
    }

    /// `AAS_NumberClusterAreas`: numbers the areas and portals of a
    /// cluster: first the areas with reachabilities, then the portals with
    /// reachabilities (these are the routing areas), then the areas and
    /// portals without.
    pub fn number_cluster_areas(&mut self, clusternum: i32) {
        let c = clusternum as usize;
        self.clusters[c].numareas = 0;
        self.clusters[c].numreachabilityareas = 0;
        for withreach in [true, false] {
            for i in 1..self.c_numareas() {
                if self.areasettings[i as usize].cluster != clusternum {
                    continue;
                }
                if (self.area_reachability(i) != 0) != withreach {
                    continue;
                }
                self.areasettings[i as usize].clusterareanum = self.clusters[c].numareas;
                self.clusters[c].numareas += 1;
                if withreach {
                    self.clusters[c].numreachabilityareas += 1;
                }
            }
            let cluster = self.clusters[c];
            for i in 0..cluster.numportals {
                let portalnum = self.portalindex[(cluster.firstportal + i) as usize] as usize;
                let portalarea = self.portals[portalnum].areanum;
                if (self.area_reachability(portalarea) != 0) != withreach {
                    continue;
                }
                let side = if self.portals[portalnum].frontcluster == clusternum { 0 } else { 1 };
                self.portals[portalnum].clusterareanum[side] = self.clusters[c].numareas;
                self.clusters[c].numareas += 1;
                if withreach {
                    self.clusters[c].numreachabilityareas += 1;
                }
            }
        }
    }

    /// `AAS_FindClusters`: floods a new cluster from every area with
    /// reachabilities that isn't in one yet. False if the flooding failed
    /// (a portal was dropped; the caller starts over).
    pub fn find_clusters(&mut self) -> bool {
        self.remove_cluster_areas();
        for i in 1..self.c_numareas() {
            let s = self.areasettings[i as usize];
            if s.cluster != 0 {
                continue;
            }
            // flooding through reachabilities only: skip areas without
            if NOFACEFLOOD && s.numreachableareas == 0 {
                continue;
            }
            if s.contents & AREACONTENTS_CLUSTERPORTAL != 0 {
                continue;
            }
            if self.clusters.len() >= AAS_MAX_CLUSTERS {
                bot_print!(PRT_FATAL, "AAS_MAX_CLUSTERS\n");
                return false;
            }
            let clusternum = self.clusters.len() as i32;
            self.clusters.push(AasCluster {
                numareas: 0,
                numreachabilityareas: 0,
                firstportal: self.portalindex.len() as i32,
                numportals: 0,
            });
            if !self.flood_cluster_areas_r(i, clusternum) {
                return false;
            }
            if !self.flood_cluster_areas_using_reachabilities(clusternum) {
                return false;
            }
            self.number_cluster_areas(clusternum);
        }
        true
    }

    /// `AAS_CreatePortals`: a portal for every cluster portal area.
    pub fn create_portals(&mut self) {
        for i in 1..self.c_numareas() {
            if self.areasettings[i as usize].contents & AREACONTENTS_CLUSTERPORTAL == 0 {
                continue;
            }
            if self.portals.len() >= AAS_MAX_PORTALS {
                bot_print!(PRT_FATAL, "AAS_MAX_PORTALS\n");
                return;
            }
            self.portals.push(AasPortal { areanum: i, frontcluster: 0, backcluster: 0, clusterareanum: [0; 2] });
        }
    }

    /// `AAS_ConnectedAreas_r`: marks `areanums[curarea]` and the areas of
    /// the list connected to it through non-solid faces.
    fn connected_areas_r(&self, areanums: &[i32], connectedareas: &mut [bool], curarea: usize) {
        connectedareas[curarea] = true;
        let area = self.areas[areanums[curarea] as usize];
        for i in 0..area.numfaces {
            let (_, face) = self.c_face(&area, i);
            if face.faceflags & FACE_SOLID != 0 {
                continue;
            }
            let other = if face.frontarea != areanums[curarea] { face.frontarea } else { face.backarea };
            let Some(j) = areanums.iter().position(|&a| a == other) else { continue };
            if connectedareas[j] {
                continue;
            }
            self.connected_areas_r(areanums, connectedareas, j);
        }
    }

    /// `AAS_ConnectedAreas`: all the areas of the list are connected to
    /// each other through non-solid faces (false for an empty list).
    pub fn connected_areas(&self, areanums: &[i32]) -> bool {
        if areanums.is_empty() {
            return false;
        }
        if areanums.len() == 1 {
            return true;
        }
        let mut connected = vec![false; areanums.len()];
        self.connected_areas_r(areanums, &mut connected, 0);
        connected.iter().all(|&c| c)
    }

    /// `AAS_GetAdjacentAreasWithLessPresenceTypes_r`: adds `curareanum` to
    /// the list, then recursively the adjacent areas that allow a strict
    /// subset of its presence types (e.g. crouch areas next to a normal
    /// area).
    pub fn get_adjacent_areas_with_less_presence_types_r(&self, areanums: &mut Vec<i32>, curareanum: i32) {
        areanums.push(curareanum);
        let area = self.areas[curareanum as usize];
        let presencetype = self.areasettings[curareanum as usize].presencetype;
        for i in 0..area.numfaces {
            let (_, face) = self.c_face(&area, i);
            if face.faceflags & FACE_SOLID != 0 {
                continue;
            }
            let other = if face.frontarea != curareanum { face.frontarea } else { face.backarea };
            let otherpresencetype = self.areasettings[other as usize].presencetype;
            if (presencetype & !otherpresencetype) != 0 && (otherpresencetype & !presencetype) == 0 {
                if areanums.contains(&other) {
                    continue;
                }
                if areanums.len() >= MAX_PORTALAREAS {
                    bot_print!(PRT_FATAL, "MAX_PORTALAREAS\n");
                    return;
                }
                self.get_adjacent_areas_with_less_presence_types_r(areanums, other);
            }
        }
    }

    /// `AAS_CheckAreaForPossiblePortals`: tests whether a grounded area
    /// (with its adjacent lesser presence type areas) forms a passage:
    /// all its open faces lie in one of two planes, every area of the
    /// group has faces in both, the areas on each side are connected, and
    /// no front face shares an edge with a back face. If so the group
    /// becomes a cluster portal (and route portal); returns the number of
    /// areas made portals.
    pub fn check_area_for_possible_portals(&mut self, areanum: i32) -> i32 {
        let s = self.areasettings[areanum as usize];
        if s.contents & AREACONTENTS_CLUSTERPORTAL != 0 {
            return 0;
        }
        if s.areaflags & AREA_GROUNDED == 0 {
            return 0;
        }
        let mut areanums = Vec::new();
        self.get_adjacent_areas_with_less_presence_types_r(&mut areanums, areanum);
        let numareas = areanums.len();
        let mut numareafrontfaces = vec![0; numareas];
        let mut numareabackfaces = vec![0; numareas];
        let mut frontfacenums = Vec::new();
        let mut backfacenums = Vec::new();
        let mut frontareanums: Vec<i32> = Vec::new();
        let mut backareanums: Vec<i32> = Vec::new();
        let mut frontplanenum = -1;
        let mut backplanenum = -1;
        for i in 0..numareas {
            let area = self.areas[areanums[i] as usize];
            for j in 0..area.numfaces {
                let (facenum, face) = self.c_face(&area, j);
                if face.faceflags & FACE_SOLID != 0 {
                    continue;
                }
                // faces between areas of the group don't count
                if (0..numareas).any(|k| k != i && (face.frontarea == areanums[k] || face.backarea == areanums[k])) {
                    continue;
                }
                let other = if face.frontarea == areanums[i] { face.backarea } else { face.frontarea };
                // next to another portal
                if self.areasettings[other as usize].contents & AREACONTENTS_CLUSTERPORTAL != 0 {
                    return 0;
                }
                // the plane regardless of its side
                let faceplanenum = face.planenum & !1;
                if frontplanenum < 0 || faceplanenum == frontplanenum {
                    frontplanenum = faceplanenum;
                    frontfacenums.push(facenum);
                    if !frontareanums.contains(&other) {
                        frontareanums.push(other);
                    }
                    numareafrontfaces[i] += 1;
                } else if backplanenum < 0 || faceplanenum == backplanenum {
                    backplanenum = faceplanenum;
                    backfacenums.push(facenum);
                    if !backareanums.contains(&other) {
                        backareanums.push(other);
                    }
                    numareabackfaces[i] += 1;
                } else {
                    return 0;
                }
            }
        }
        if (0..numareas).any(|i| numareafrontfaces[i] == 0 || numareabackfaces[i] == 0) {
            return 0;
        }
        if !self.connected_areas(&frontareanums) {
            return 0;
        }
        if !self.connected_areas(&backareanums) {
            return 0;
        }
        // no front face may share an edge with a back face
        for &ff in &frontfacenums {
            let frontface = self.faces[ff as usize];
            for fen in 0..frontface.numedges {
                let frontedgenum = self.edgeindex[(frontface.firstedge + fen) as usize].abs();
                for &bf in &backfacenums {
                    let backface = self.faces[bf as usize];
                    for ben in 0..backface.numedges {
                        if self.edgeindex[(backface.firstedge + ben) as usize].abs() == frontedgenum {
                            return 0;
                        }
                    }
                }
            }
        }
        for &a in &areanums {
            self.areasettings[a as usize].contents |= AREACONTENTS_CLUSTERPORTAL | AREACONTENTS_ROUTEPORTAL;
        }
        numareas as i32
    }

    /// `AAS_FindPossiblePortals`.
    pub fn find_possible_portals(&mut self) {
        let mut numpossibleportals = 0;
        for i in 1..self.c_numareas() {
            numpossibleportals += self.check_area_for_possible_portals(i);
        }
        bot_print!(PRT_MESSAGE, "\r{:6} possible portal areas\n", numpossibleportals);
    }

    /// `AAS_RemoveAllPortals`: clears every cluster portal flag.
    pub fn remove_all_portals(&mut self) {
        for s in self.areasettings.iter_mut().skip(1) {
            s.contents &= !AREACONTENTS_CLUSTERPORTAL;
        }
    }

    /// `AAS_TestPortals`: every portal must have a front and a back
    /// cluster; the first one that doesn't loses its portal flag and false
    /// is returned.
    pub fn test_portals(&mut self) -> bool {
        for i in 1..self.portals.len() {
            let portal = self.portals[i];
            if portal.frontcluster == 0 || portal.backcluster == 0 {
                self.areasettings[portal.areanum as usize].contents &= !AREACONTENTS_CLUSTERPORTAL;
                return false;
            }
        }
        true
    }

    /// `AAS_CountForcedClusterPortals`: reports the portal areas set by
    /// the map.
    pub fn count_forced_cluster_portals(&self) {
        let num = self.areasettings.iter().skip(1).filter(|s| s.contents & AREACONTENTS_CLUSTERPORTAL != 0).count();
        bot_print!(PRT_MESSAGE, "{:6} forced portal areas\n", num);
    }

    /// `AAS_CreateViewPortals`: cluster portals are also view portals.
    pub fn create_view_portals(&mut self) {
        for s in self.areasettings.iter_mut().skip(1) {
            if s.contents & AREACONTENTS_CLUSTERPORTAL != 0 {
                s.contents |= AREACONTENTS_VIEWPORTAL;
            }
        }
    }

    /// `AAS_SetViewPortalsAsClusterPortals`: makes the view portals of a
    /// previous clustering cluster portals again.
    pub fn set_view_portals_as_cluster_portals(&mut self) {
        for s in self.areasettings.iter_mut().skip(1) {
            if s.contents & AREACONTENTS_VIEWPORTAL != 0 {
                s.contents |= AREACONTENTS_CLUSTERPORTAL;
            }
        }
    }

    /// `AAS_InitClustering`: computes the portals and clusters, unless the
    /// file has them and neither `forceclustering` nor `forcereachability`
    /// is set. (`_imp` is unused; it keeps the call uniform with the other
    /// init steps.)
    pub fn init_clustering(&mut self, _imp: &mut dyn BotImport, vars: &LibVars) {
        if !self.loaded {
            return;
        }
        if !self.clusters.is_empty()
            && vars.get_value("forceclustering") as i32 == 0
            && vars.get_value("forcereachability") as i32 == 0
        {
            return;
        }
        // view portals of an earlier clustering count again
        self.set_view_portals_as_cluster_portals();
        self.count_forced_cluster_portals();
        self.remove_cluster_areas();
        self.find_possible_portals();
        self.create_view_portals();

        let mut removed_portal_areas = 0;
        bot_print!(PRT_MESSAGE, "\r{:6} removed portal areas", removed_portal_areas);
        loop {
            bot_print!(PRT_MESSAGE, "\r{:6}", removed_portal_areas);
            // portal 0 and cluster 0 are dummies
            self.portals = vec![AasPortal::default()];
            self.portalindex = Vec::new();
            self.clusters = vec![AasCluster::default()];
            self.create_portals();
            removed_portal_areas += 1;
            // a failure dropped a portal flag: try again without it
            if !self.find_clusters() {
                continue;
            }
            if !self.test_portals() {
                continue;
            }
            break;
        }
        bot_print!(PRT_MESSAGE, "\n");
        self.savefile = true;
        bot_print!(PRT_MESSAGE, "{:6} portals created\n", self.portals.len());
        bot_print!(PRT_MESSAGE, "{:6} clusters created\n", self.clusters.len());
        for (i, c) in self.clusters.iter().enumerate().skip(1) {
            bot_print!(PRT_MESSAGE, "cluster {} has {} reachability areas\n", i, c.numreachabilityareas);
        }
        // the routing cost of this clustering
        let mut numreachabilityareas: i32 = 0;
        let mut total: i32 = 0;
        for c in &self.clusters {
            let n = c.numreachabilityareas;
            numreachabilityareas = numreachabilityareas.wrapping_add(n);
            total = total.wrapping_add(n.wrapping_mul(n));
        }
        total = total.wrapping_add(numreachabilityareas.wrapping_mul(self.portals.len() as i32));
        bot_print!(PRT_MESSAGE, "{:6} total reachability areas\n", numreachabilityareas);
        bot_print!(PRT_MESSAGE, "{:6} AAS memory/CPU usage (the lower the better)\n", total.wrapping_mul(3));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BspTrace;

    /// An engine that is never called.
    struct NoImport;

    impl BotImport for NoImport {
        fn trace(&mut self, _: Vec3, _: Vec3, _: Vec3, _: Vec3, _: i32, _: i32) -> BspTrace {
            unreachable!()
        }
        fn entity_trace(&mut self, _: Vec3, _: Vec3, _: Vec3, _: Vec3, _: i32, _: i32) -> BspTrace {
            unreachable!()
        }
        fn point_contents(&mut self, _: Vec3) -> i32 {
            unreachable!()
        }
        fn in_pvs(&mut self, _: Vec3, _: Vec3) -> bool {
            unreachable!()
        }
        fn bsp_entity_data(&mut self) -> String {
            unreachable!()
        }
        fn bsp_model_mins_maxs_origin(&mut self, _: i32, _: Vec3) -> (Vec3, Vec3, Vec3) {
            unreachable!()
        }
        fn bot_client_command(&mut self, _: i32, _: &str) {}
        fn read_file(&mut self, _: &str) -> Option<Vec<u8>> {
            None
        }
        fn write_file(&mut self, _: &str, _: &[u8]) -> bool {
            false
        }
    }

    /// A row of `n` areas (1..=n) without geometry, each with walk
    /// reachabilities to its neighbours; `portals` are made cluster portal
    /// areas.
    fn chain(n: i32, portals: &[i32]) -> AasWorld {
        let mut w = AasWorld { loaded: true, ..Default::default() };
        w.areas = vec![AasArea::default(); n as usize + 1];
        w.areasettings = vec![AasAreaSettings::default(); n as usize + 1];
        w.reachability = vec![AasReachability::default()];
        for a in 1..=n {
            let s = &mut w.areasettings[a as usize];
            s.presencetype = PRESENCE_NORMAL;
            s.areaflags = AREA_GROUNDED;
            if portals.contains(&a) {
                s.contents = AREACONTENTS_CLUSTERPORTAL;
            }
            s.firstreachablearea = w.reachability.len() as i32;
            for b in [a - 1, a + 1] {
                if (1..=n).contains(&b) {
                    w.reachability.push(AasReachability { areanum: b, traveltype: TRAVEL_WALK, ..Default::default() });
                    s.numreachableareas += 1;
                }
            }
        }
        w
    }

    #[test]
    fn clusters_split_at_a_portal() {
        let mut w = chain(5, &[3]);
        w.init_clustering(&mut NoImport, &LibVars::new());
        // dummy + two clusters, dummy + one portal
        assert_eq!(w.clusters.len(), 3);
        assert_eq!(w.portals.len(), 2);
        let p = w.portals[1];
        assert_eq!(p.areanum, 3);
        assert_eq!((p.frontcluster, p.backcluster), (1, 2));
        assert_eq!(w.areasettings[3].cluster, -1);
        assert_eq!(w.areasettings[1].cluster, 1);
        assert_eq!(w.areasettings[2].cluster, 1);
        assert_eq!(w.areasettings[4].cluster, 2);
        assert_eq!(w.areasettings[5].cluster, 2);
        // two areas plus the portal in each cluster, all with reachability
        assert_eq!(w.clusters[1].numareas, 3);
        assert_eq!(w.clusters[1].numreachabilityareas, 3);
        assert_eq!(w.areasettings[1].clusterareanum, 0);
        assert_eq!(w.areasettings[2].clusterareanum, 1);
        assert_eq!(p.clusterareanum, [2, 2]);
        assert_eq!(w.portalindex, vec![1, 1]);
        assert_eq!(w.clusters[2].firstportal, 1);
        // the portal is a view portal too
        assert!(w.areasettings[3].contents & AREACONTENTS_VIEWPORTAL != 0);
        assert!(w.savefile);
    }

    #[test]
    fn dead_end_portal_is_dropped() {
        // a portal at the end of the row has only one cluster
        let mut w = chain(4, &[4]);
        w.init_clustering(&mut NoImport, &LibVars::new());
        assert_eq!(w.clusters.len(), 2);
        assert_eq!(w.portals.len(), 1);
        assert!(w.areasettings[4].contents & AREACONTENTS_CLUSTERPORTAL == 0);
        assert!((1..=4).all(|a| w.areasettings[a].cluster == 1));
        assert_eq!(w.clusters[1].numareas, 4);
    }

    #[test]
    fn existing_clusters_are_kept() {
        let mut w = chain(3, &[]);
        w.clusters = vec![AasCluster::default(), AasCluster { numareas: 42, ..Default::default() }];
        w.init_clustering(&mut NoImport, &LibVars::new());
        assert_eq!(w.clusters[1].numareas, 42);
        let mut vars = LibVars::new();
        vars.set("forceclustering", "1");
        w.init_clustering(&mut NoImport, &vars);
        assert_eq!(w.clusters.len(), 2);
        assert_eq!(w.clusters[1].numareas, 3);
    }

    #[test]
    fn connected_area_lists() {
        let w = chain(2, &[]);
        assert!(!w.connected_areas(&[]));
        assert!(w.connected_areas(&[1]));
        // no faces between them
        assert!(!w.connected_areas(&[1, 2]));
    }
}
