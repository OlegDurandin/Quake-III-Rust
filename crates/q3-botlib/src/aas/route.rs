//! AAS routing: travel times between areas and the routing caches.
//!
//! Port of `code/botlib/be_aas_route.c`.
//!
//! Routing works per cluster. An *area cache* holds, for one goal area,
//! the travel time from every reachability area of one cluster to that
//! goal (and the reachability to take). A *portal cache* holds, for one
//! goal area anywhere in the world, the travel time from every cluster
//! portal to it. A route between clusters goes start → portal of the start
//! cluster (area cache) → goal (portal cache).
//!
//! The C code keeps the caches in doubly linked lists of heap blocks: one
//! list per (cluster, area) and per portal-cache goal area, plus a global
//! least-recently-used list. Here the caches live in a slot vector and the
//! lists link slot indexes. The C byte budget is kept: every cache is
//! charged the size it had in the 32-bit retail build, and the oldest
//! caches are dropped while the total exceeds `max_routingcache` KB.

use std::collections::VecDeque;

use q3_shared::math::{Vec3, q_random};

use super::*;
use crate::crc::crc_process_string;
use crate::libvar::LibVars;
use crate::{BotImport, PRT_ERROR, PRT_FATAL, PRT_MESSAGE, PRT_WARNING, bot_print};

// travel time (hundredths of a second) is distance * 100 / speed
const DISTANCEFACTOR_CROUCH: f32 = 1.3;
const DISTANCEFACTOR_SWIM: f32 = 1.0;
const DISTANCEFACTOR_WALK: f32 = 0.33;

/// `MAX_REACHABILITYPASSAREAS`: most areas recorded for one reachability.
const MAX_REACHABILITYPASSAREAS: usize = 32;

pub const CACHETYPE_PORTAL: u8 = 0;
pub const CACHETYPE_AREA: u8 = 1;

/// `RCID`: "MERC" as a big-endian character constant.
pub const RCID: i32 = ((b'C' as i32) << 24) + ((b'R' as i32) << 16) + ((b'E' as i32) << 8) + b'M' as i32;
/// `RCVERSION`.
pub const RCVERSION: i32 = 2;

/// `sizeof(aas_routingcache_t)` in the 32-bit retail build; the `.rcd`
/// files store caches in that layout.
const ROUTINGCACHE_HEADER_SIZE: usize = 64;
/// Offset of `traveltimes` in the retail layout.
const ROUTINGCACHE_TRAVELTIMES_OFS: usize = 60;
/// `sizeof(routecacheheader_t)`.
const ROUTECACHEHEADER_SIZE: usize = 32;

/// `aas_routingcache_t`.
#[derive(Debug, Clone, Default)]
pub struct RoutingCache {
    /// `CACHETYPE_PORTAL` or `CACHETYPE_AREA`.
    pub kind: u8,
    /// Last time the cache was used.
    pub time: f32,
    /// Bytes the cache is charged (the retail allocation size).
    pub size: i32,
    pub cluster: i32,
    /// The goal area of the cache.
    pub areanum: i32,
    pub origin: Vec3,
    pub starttraveltime: f32,
    pub travelflags: i32,
    /// Neighbours in the per-area cache list.
    prev: Option<usize>,
    next: Option<usize>,
    /// Neighbours in the least-recently-used list.
    time_prev: Option<usize>,
    time_next: Option<usize>,
    /// Reachability to use, relative to the area's first reachability.
    pub reachabilities: Vec<u8>,
    /// Travel time from every area (0: unreachable).
    pub traveltimes: Vec<u16>,
}

/// Where the travel times through the area of an update come from.
#[derive(Debug, Clone, Copy, Default)]
enum AreaTravelTimes {
    /// All zero (the start area).
    #[default]
    Zero,
    /// `areatraveltimes[area][reach]`.
    Reach(usize, usize),
}

/// `aas_routingupdate_t`. The C linked update list becomes a queue of
/// update indexes; `inlist` still keeps an update queued once.
#[derive(Debug, Clone, Copy, Default)]
struct RoutingUpdate {
    cluster: i32,
    areanum: i32,
    start: Vec3,
    tmptraveltime: u16,
    areatraveltimes: AreaTravelTimes,
    inlist: bool,
}

/// `aas_reversedlink_t`: area `areanum` reaches this area through
/// reachability `linknum`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReversedLink {
    pub linknum: i32,
    pub areanum: i32,
}

/// `aas_reachabilityareas_t`: the areas a reachability passes through, in
/// `reachabilityareaindex`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReachabilityAreas {
    pub firstarea: i32,
    pub numareas: i32,
}

/// The routing fields of the C `aasworld` plus the file-scope globals of
/// `be_aas_route.c`.
#[derive(Default)]
pub struct RouteState {
    /// `travelflagfortype`.
    pub travelflagfortype: [i32; MAX_TRAVELTYPES],
    /// `areacontentstravelflags`.
    pub areacontentstravelflags: Vec<i32>,
    /// `areaupdate`, indexed by cluster area number.
    areaupdate: Vec<RoutingUpdate>,
    /// `portalupdate`, `numportals + 1` entries.
    portalupdate: Vec<RoutingUpdate>,
    /// Routing updates this frame, reset by [`AasWorld::routing_frame_reset`].
    pub frameroutingupdates: i32,
    /// `reversedreachability`: per area, the links leading into it, in the
    /// order the C list is walked.
    pub reversedreachability: Vec<Vec<ReversedLink>>,
    /// `areatraveltimes[area][reach][revlink]`: time from where reversed
    /// link `revlink` enters `area` to the start of reachability `reach`.
    pub areatraveltimes: Vec<Vec<Vec<u16>>>,
    /// Cache slots; `None` is a free slot.
    caches: Vec<Option<RoutingCache>>,
    free_slots: Vec<usize>,
    /// `clusterareacache[cluster][clusterareanum]`: list heads.
    clusterareacache: Vec<Vec<Option<usize>>>,
    /// `portalcache[areanum]`: list heads.
    portalcache: Vec<Option<usize>>,
    oldestcache: Option<usize>,
    newestcache: Option<usize>,
    /// `portalmaxtraveltimes`.
    pub portalmaxtraveltimes: Vec<i32>,
    /// `reachabilityareaindex`.
    pub reachabilityareaindex: Vec<i32>,
    /// `reachabilityareas`.
    pub reachabilityareas: Vec<ReachabilityAreas>,
    pub numareacacheupdates: i32,
    pub numportalcacheupdates: i32,
    /// `routingcachesize`: bytes in use by caches.
    pub routingcachesize: i32,
    /// `max_routingcachesize`: byte budget.
    pub max_routingcachesize: i32,
    /// `hidetraveltimes` of `AAS_NearestHideArea`.
    hidetraveltimes: Vec<u16>,
    /// Update fields of `AAS_NearestHideArea`, indexed by area number.
    hideupdate: Vec<RoutingUpdate>,
    /// Seed for `AAS_RandomGoalArea` (C uses `rand()`).
    pub randomseed: i32,
    /// `bot_developer`: enables the out-of-range error messages.
    pub developer: bool,
}

impl RouteState {
    fn cache(&self, i: usize) -> &RoutingCache {
        self.caches[i].as_ref().expect("routing cache slot in use")
    }

    fn cache_mut(&mut self, i: usize) -> &mut RoutingCache {
        self.caches[i].as_mut().expect("routing cache slot in use")
    }

    /// Number of live routing caches.
    pub fn num_caches(&self) -> usize {
        self.caches.len() - self.free_slots.len()
    }
}

/// The `aas_area_t` lump as the bytes the C CRC sees.
fn areas_bytes(areas: &[AasArea]) -> Vec<u8> {
    let mut out = Vec::with_capacity(areas.len() * 48);
    for a in areas {
        for v in [a.areanum, a.numfaces, a.firstface] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        for v in [a.mins, a.maxs, a.center] {
            for f in v.0 {
                out.extend_from_slice(&f.to_le_bytes());
            }
        }
    }
    out
}

/// The `aas_cluster_t` lump as the bytes the C CRC sees.
fn clusters_bytes(clusters: &[AasCluster]) -> Vec<u8> {
    let mut out = Vec::with_capacity(clusters.len() * 16);
    for c in clusters {
        for v in [c.numareas, c.numreachabilityareas, c.numportals, c.firstportal] {
            out.extend_from_slice(&v.to_le_bytes());
        }
    }
    out
}

fn read_i32(data: &[u8], ofs: usize) -> Option<i32> {
    data.get(ofs..ofs + 4).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

fn read_f32(data: &[u8], ofs: usize) -> Option<f32> {
    read_i32(data, ofs).map(|v| f32::from_bits(v as u32))
}

impl AasWorld {
    fn numareas(&self) -> i32 {
        self.areas.len() as i32
    }

    fn numportals(&self) -> i32 {
        self.portals.len() as i32
    }

    fn numclusters(&self) -> i32 {
        self.clusters.len() as i32
    }

    fn reachabilitysize(&self) -> i32 {
        self.reachability.len() as i32
    }

    /// `AAS_RoutingInfo`: prints cache statistics.
    pub fn routing_info(&self) {
        bot_print!(PRT_MESSAGE, "{} area cache updates\n", self.route.numareacacheupdates);
        bot_print!(PRT_MESSAGE, "{} portal cache updates\n", self.route.numportalcacheupdates);
        bot_print!(PRT_MESSAGE, "{} bytes routing cache\n", self.route.routingcachesize);
    }

    /// `AAS_ClusterAreaNum`: the number of `areanum` within `cluster`; the
    /// area must be in the cluster or be one of its portals.
    pub fn cluster_area_num(&self, cluster: i32, areanum: i32) -> i32 {
        let areacluster = self.areasettings[areanum as usize].cluster;
        if areacluster > 0 {
            self.areasettings[areanum as usize].clusterareanum
        } else {
            let portal = &self.portals[(-areacluster) as usize];
            let side = (portal.frontcluster != cluster) as usize;
            portal.clusterareanum[side]
        }
    }

    /// `AAS_InitTravelFlagFromType`: the travel type → travel flag table.
    pub fn init_travel_flag_from_type(&mut self) {
        let t = &mut self.route.travelflagfortype;
        t.fill(TFL_INVALID);
        for (ty, fl) in [
            (TRAVEL_INVALID, TFL_INVALID),
            (TRAVEL_WALK, TFL_WALK),
            (TRAVEL_CROUCH, TFL_CROUCH),
            (TRAVEL_BARRIERJUMP, TFL_BARRIERJUMP),
            (TRAVEL_JUMP, TFL_JUMP),
            (TRAVEL_LADDER, TFL_LADDER),
            (TRAVEL_WALKOFFLEDGE, TFL_WALKOFFLEDGE),
            (TRAVEL_SWIM, TFL_SWIM),
            (TRAVEL_WATERJUMP, TFL_WATERJUMP),
            (TRAVEL_TELEPORT, TFL_TELEPORT),
            (TRAVEL_ELEVATOR, TFL_ELEVATOR),
            (TRAVEL_ROCKETJUMP, TFL_ROCKETJUMP),
            (TRAVEL_BFGJUMP, TFL_BFGJUMP),
            (TRAVEL_GRAPPLEHOOK, TFL_GRAPPLEHOOK),
            (TRAVEL_DOUBLEJUMP, TFL_DOUBLEJUMP),
            (TRAVEL_RAMPJUMP, TFL_RAMPJUMP),
            (TRAVEL_STRAFEJUMP, TFL_STRAFEJUMP),
            (TRAVEL_JUMPPAD, TFL_JUMPPAD),
            (TRAVEL_FUNCBOB, TFL_FUNCBOB),
        ] {
            t[ty as usize] = fl;
        }
    }

    /// `AAS_TravelFlagForType_inline` / `AAS_TravelFlagForType`: the travel
    /// flags of a reachability travel type (with its team flag bits).
    ///
    /// ioq3 fix: the team bits are tested on `traveltype`; retail tested
    /// the still-zero result, so `TFL_NOTTEAM1/2` were never set.
    pub fn travel_flag_for_type(&self, traveltype: i32) -> i32 {
        let mut tfl = 0;
        if traveltype & TRAVELFLAG_NOTTEAM1 != 0 {
            tfl |= TFL_NOTTEAM1;
        }
        if traveltype & TRAVELFLAG_NOTTEAM2 != 0 {
            tfl |= TFL_NOTTEAM2;
        }
        let traveltype = traveltype & TRAVELTYPE_MASK;
        if traveltype < 0 || traveltype >= MAX_TRAVELTYPES as i32 {
            return TFL_INVALID;
        }
        tfl | self.route.travelflagfortype[traveltype as usize]
    }

    /// `AAS_UnlinkCache`: removes a cache from the least-recently-used list.
    fn unlink_cache(&mut self, idx: usize) {
        let (tp, tn) = {
            let c = self.route.cache(idx);
            (c.time_prev, c.time_next)
        };
        match tn {
            Some(n) => self.route.cache_mut(n).time_prev = tp,
            None => self.route.newestcache = tp,
        }
        match tp {
            Some(p) => self.route.cache_mut(p).time_next = tn,
            None => self.route.oldestcache = tn,
        }
        let c = self.route.cache_mut(idx);
        c.time_next = None;
        c.time_prev = None;
    }

    /// `AAS_LinkCache`: appends a cache to the least-recently-used list as
    /// the newest one.
    fn link_cache(&mut self, idx: usize) {
        let newest = self.route.newestcache;
        match newest {
            Some(n) => self.route.cache_mut(n).time_next = Some(idx),
            None => self.route.oldestcache = Some(idx),
        }
        let c = self.route.cache_mut(idx);
        c.time_prev = newest;
        c.time_next = None;
        self.route.newestcache = Some(idx);
    }

    /// `AAS_FreeRoutingCache`: drops a cache (already removed from its
    /// per-area list).
    fn free_routing_cache(&mut self, idx: usize) {
        self.unlink_cache(idx);
        let size = self.route.cache(idx).size;
        self.route.routingcachesize -= size;
        self.route.caches[idx] = None;
        self.route.free_slots.push(idx);
    }

    /// Frees a whole per-area cache list starting at `head`.
    fn free_cache_list(&mut self, mut head: Option<usize>) {
        while let Some(i) = head {
            head = self.route.cache(i).next;
            self.free_routing_cache(i);
        }
    }

    /// `AAS_RemoveRoutingCacheInCluster`.
    pub fn remove_routing_cache_in_cluster(&mut self, clusternum: i32) {
        let Some(lists) = self.route.clusterareacache.get_mut(clusternum as usize) else {
            return;
        };
        let heads: Vec<Option<usize>> = lists.iter_mut().map(Option::take).collect();
        for h in heads {
            self.free_cache_list(h);
        }
    }

    /// `AAS_RemoveRoutingCacheUsingArea`: drops every cache that may route
    /// through `areanum`: the area caches of its cluster (both clusters for
    /// a portal) and all portal caches.
    pub fn remove_routing_cache_using_area(&mut self, areanum: i32) {
        let clusternum = self.areasettings[areanum as usize].cluster;
        if clusternum > 0 {
            self.remove_routing_cache_in_cluster(clusternum);
        } else {
            let portal = self.portals[(-clusternum) as usize];
            self.remove_routing_cache_in_cluster(portal.frontcluster);
            self.remove_routing_cache_in_cluster(portal.backcluster);
        }
        let heads: Vec<Option<usize>> = self.route.portalcache.iter_mut().map(Option::take).collect();
        for h in heads {
            self.free_cache_list(h);
        }
    }

    /// `AAS_EnableRoutingArea`: enables (`enable > 0`), disables
    /// (`enable == 0`) or only queries (`enable < 0`) routing through an
    /// area. Returns 1 if the area was enabled before the call.
    pub fn enable_routing_area(&mut self, areanum: i32, enable: i32) -> i32 {
        if areanum <= 0 || areanum >= self.numareas() {
            if self.route.developer {
                bot_print!(PRT_ERROR, "AAS_EnableRoutingArea: areanum {} out of range\n", areanum);
            }
            return 0;
        }
        let a = areanum as usize;
        let flags = self.areasettings[a].areaflags & AREA_DISABLED;
        if enable < 0 {
            return (flags == 0) as i32;
        }
        if enable != 0 {
            self.areasettings[a].areaflags &= !AREA_DISABLED;
        } else {
            self.areasettings[a].areaflags |= AREA_DISABLED;
        }
        if flags != self.areasettings[a].areaflags & AREA_DISABLED {
            self.remove_routing_cache_using_area(areanum);
        }
        (flags == 0) as i32
    }

    /// `AAS_GetAreaContentsTravelFlags`: travel flags for moving through an
    /// area, from its contents.
    pub fn get_area_contents_travel_flags(&self, areanum: i32) -> i32 {
        let s = &self.areasettings[areanum as usize];
        let contents = s.contents;
        let mut tfl = if contents & AREACONTENTS_WATER != 0 {
            TFL_WATER
        } else if contents & AREACONTENTS_SLIME != 0 {
            TFL_SLIME
        } else if contents & AREACONTENTS_LAVA != 0 {
            TFL_LAVA
        } else {
            TFL_AIR
        };
        if contents & AREACONTENTS_DONOTENTER != 0 {
            tfl |= TFL_DONOTENTER;
        }
        if contents & AREACONTENTS_NOTTEAM1 != 0 {
            tfl |= TFL_NOTTEAM1;
        }
        if contents & AREACONTENTS_NOTTEAM2 != 0 {
            tfl |= TFL_NOTTEAM2;
        }
        if s.areaflags & AREA_BRIDGE != 0 {
            tfl |= TFL_BRIDGE;
        }
        tfl
    }

    /// `AAS_AreaContentsTravelFlags`: the precomputed contents travel flags
    /// of an area.
    pub fn area_contents_travel_flags(&self, areanum: i32) -> i32 {
        self.route.areacontentstravelflags[areanum as usize]
    }

    /// `AAS_InitAreaContentsTravelFlags`.
    pub fn init_area_contents_travel_flags(&mut self) {
        self.route.areacontentstravelflags = (0..self.numareas()).map(|i| self.get_area_contents_travel_flags(i)).collect();
    }

    /// `AAS_CreateReversedReachability`: for every area, the reachabilities
    /// of other areas that lead into it. As in C, at most 128
    /// reachabilities per area are used.
    pub fn create_reversed_reachability(&mut self) {
        let numareas = self.areas.len();
        let mut rev: Vec<Vec<ReversedLink>> = vec![Vec::new(); numareas];
        for i in 1..numareas {
            let s = self.areasettings[i];
            if s.numreachableareas >= 128 {
                bot_print!(PRT_WARNING, "area {} has more than 128 reachabilities\n", i);
            }
            for n in 0..s.numreachableareas.min(128) {
                let linknum = s.firstreachablearea + n;
                let target = self.reachability[linknum as usize].areanum as usize;
                rev[target].push(ReversedLink { linknum, areanum: i as i32 });
            }
        }
        // the C lists are built by prepending, so they are walked newest
        // link first
        for l in &mut rev {
            l.reverse();
        }
        self.route.reversedreachability = rev;
    }

    /// `AAS_AreaTravelTime`: time to move between two points inside an
    /// area, at the speed the area allows. Never zero.
    pub fn area_travel_time(&self, areanum: i32, start: Vec3, end: Vec3) -> u16 {
        let mut dist = (start - end).length();
        let s = &self.areasettings[areanum as usize];
        if s.presencetype & PRESENCE_NORMAL == 0 {
            dist *= DISTANCEFACTOR_CROUCH;
        } else if s.areaflags & AREA_LIQUID != 0 {
            dist *= DISTANCEFACTOR_SWIM;
        } else {
            dist *= DISTANCEFACTOR_WALK;
        }
        let intdist = (dist as i32).max(1);
        intdist as u16
    }

    /// `AAS_CalculateAreaTravelTimes`: for every area, the time from each
    /// entry point (end of a reversed link) to the start of each of its
    /// reachabilities.
    pub fn calculate_area_travel_times(&mut self) {
        let numareas = self.areas.len();
        let mut all = Vec::with_capacity(numareas);
        for i in 0..numareas {
            let s = self.areasettings[i];
            let revreach = &self.route.reversedreachability[i];
            let mut per_reach = Vec::with_capacity(s.numreachableareas.max(0) as usize);
            for l in 0..s.numreachableareas {
                let reach = &self.reachability[(s.firstreachablearea + l) as usize];
                let times = revreach
                    .iter()
                    .map(|rl| self.area_travel_time(i as i32, self.reachability[rl.linknum as usize].end, reach.start))
                    .collect();
                per_reach.push(times);
            }
            all.push(per_reach);
        }
        self.route.areatraveltimes = all;
    }

    /// `AAS_PortalMaxTravelTime`: the longest time needed to cross a portal
    /// area, over all entry points and reachabilities.
    pub fn portal_max_travel_time(&self, portalnum: i32) -> i32 {
        let portal = &self.portals[portalnum as usize];
        self.route.areatraveltimes[portal.areanum as usize]
            .iter()
            .flat_map(|v| v.iter())
            .fold(0, |m, &t| m.max(t as i32))
    }

    /// `AAS_InitPortalMaxTravelTimes`.
    pub fn init_portal_max_travel_times(&mut self) {
        self.route.portalmaxtraveltimes = (0..self.numportals()).map(|i| self.portal_max_travel_time(i)).collect();
    }

    /// `AAS_FreeOldestCache`: frees the least recently used cache, never an
    /// area cache whose goal is a portal. Returns false if nothing could be
    /// freed.
    pub fn free_oldest_cache(&mut self) -> bool {
        let mut cur = self.route.oldestcache;
        while let Some(i) = cur {
            let c = self.route.cache(i);
            if c.kind == CACHETYPE_AREA && self.areasettings[c.areanum as usize].cluster < 0 {
                cur = c.time_next;
                continue;
            }
            break;
        }
        let Some(i) = cur else {
            return false;
        };
        let (kind, cluster, areanum, prev, next) = {
            let c = self.route.cache(i);
            (c.kind, c.cluster, c.areanum, c.prev, c.next)
        };
        if let Some(p) = prev {
            self.route.cache_mut(p).next = next;
        } else if kind == CACHETYPE_AREA {
            let can = self.cluster_area_num(cluster, areanum);
            self.route.clusterareacache[cluster as usize][can as usize] = next;
        } else {
            self.route.portalcache[areanum as usize] = next;
        }
        if let Some(n) = next {
            self.route.cache_mut(n).prev = prev;
        }
        self.free_routing_cache(i);
        true
    }

    /// `AAS_AllocRoutingCache`: a new cache for `numtraveltimes` areas,
    /// charged its retail allocation size.
    fn alloc_routing_cache(&mut self, numtraveltimes: i32) -> usize {
        let n = numtraveltimes.max(0) as usize;
        let size = (ROUTINGCACHE_HEADER_SIZE + n * 2 + n) as i32;
        self.route.routingcachesize += size;
        let cache = RoutingCache { size, traveltimes: vec![0; n], reachabilities: vec![0; n], ..Default::default() };
        self.store_cache(cache)
    }

    fn store_cache(&mut self, cache: RoutingCache) -> usize {
        if let Some(i) = self.route.free_slots.pop() {
            self.route.caches[i] = Some(cache);
            i
        } else {
            self.route.caches.push(Some(cache));
            self.route.caches.len() - 1
        }
    }

    /// `AAS_FreeAllClusterAreaCache`.
    pub fn free_all_cluster_area_cache(&mut self) {
        let lists = std::mem::take(&mut self.route.clusterareacache);
        for h in lists.into_iter().flatten() {
            self.free_cache_list(h);
        }
    }

    /// `AAS_InitClusterAreaCache`: empty cache lists for every area of
    /// every cluster.
    pub fn init_cluster_area_cache(&mut self) {
        self.route.clusterareacache = self.clusters.iter().map(|c| vec![None; c.numareas.max(0) as usize]).collect();
    }

    /// `AAS_FreeAllPortalCache`.
    pub fn free_all_portal_cache(&mut self) {
        let heads = std::mem::take(&mut self.route.portalcache);
        for h in heads {
            self.free_cache_list(h);
        }
    }

    /// `AAS_InitPortalCache`.
    pub fn init_portal_cache(&mut self) {
        self.route.portalcache = vec![None; self.areas.len()];
    }

    /// `AAS_InitRoutingUpdate`: the work arrays of the routing algorithm.
    pub fn init_routing_update(&mut self) {
        let maxreachabilityareas = self.clusters.iter().map(|c| c.numreachabilityareas).max().unwrap_or(0).max(0);
        self.route.areaupdate = vec![RoutingUpdate::default(); maxreachabilityareas as usize];
        self.route.portalupdate = vec![RoutingUpdate::default(); self.portals.len() + 1];
    }

    /// `AAS_CreateAllRoutingCache`: computes the route between every pair
    /// of areas with reachabilities (for writing a route cache file).
    pub fn create_all_routing_cache(&mut self) {
        self.initialized = true;
        bot_print!(PRT_MESSAGE, "AAS_CreateAllRoutingCache\n");
        let numareas = self.numareas();
        for i in 1..numareas {
            if self.areasettings[i as usize].numreachableareas == 0 {
                continue;
            }
            for j in 1..numareas {
                if i == j || self.areasettings[j as usize].numreachableareas == 0 {
                    continue;
                }
                let center = self.areas[i as usize].center;
                self.area_travel_time_to_goal_area(i, Some(center), j, TFL_DEFAULT);
            }
        }
        self.initialized = false;
    }

    /// The bytes a cache occupies in a `.rcd` file (the retail in-memory
    /// layout, pointers zeroed).
    fn cache_file_bytes(c: &RoutingCache, out: &mut Vec<u8>) {
        let n = c.traveltimes.len();
        let start = out.len();
        out.push(c.kind);
        out.extend_from_slice(&[0; 3]);
        out.extend_from_slice(&c.time.to_le_bytes());
        out.extend_from_slice(&c.size.to_le_bytes());
        out.extend_from_slice(&c.cluster.to_le_bytes());
        out.extend_from_slice(&c.areanum.to_le_bytes());
        for f in c.origin.0 {
            out.extend_from_slice(&f.to_le_bytes());
        }
        out.extend_from_slice(&c.starttraveltime.to_le_bytes());
        out.extend_from_slice(&c.travelflags.to_le_bytes());
        // prev, next, time_prev, time_next, reachabilities pointers
        out.extend_from_slice(&[0; 20]);
        for t in &c.traveltimes {
            out.extend_from_slice(&t.to_le_bytes());
        }
        // the reachabilities start sizeof(aas_routingcache_t) + 2n bytes
        // into the block
        out.resize(start + ROUTINGCACHE_HEADER_SIZE + 2 * n, 0);
        out.extend_from_slice(&c.reachabilities);
        out.resize(start + c.size as usize, 0);
    }

    /// `AAS_WriteRouteCache`: writes all caches to `maps/<map>.rcd`.
    pub fn write_route_cache(&mut self, imp: &mut dyn BotImport) {
        let mut portal = Vec::new();
        for &h in &self.route.portalcache {
            let mut cur = h;
            while let Some(i) = cur {
                portal.push(i);
                cur = self.route.cache(i).next;
            }
        }
        let mut area = Vec::new();
        for lists in &self.route.clusterareacache {
            for &h in lists {
                let mut cur = h;
                while let Some(i) = cur {
                    area.push(i);
                    cur = self.route.cache(i).next;
                }
            }
        }
        let filename = format!("maps/{}.rcd", self.mapname);
        let mut data = Vec::new();
        for v in [
            RCID,
            RCVERSION,
            self.numareas(),
            self.numclusters(),
            crc_process_string(&areas_bytes(&self.areas)) as i32,
            crc_process_string(&clusters_bytes(&self.clusters)) as i32,
            portal.len() as i32,
            area.len() as i32,
        ] {
            data.extend_from_slice(&v.to_le_bytes());
        }
        for &i in portal.iter().chain(area.iter()) {
            Self::cache_file_bytes(self.route.cache(i), &mut data);
        }
        let totalsize = data.len() - ROUTECACHEHEADER_SIZE;
        if !imp.write_file(&filename, &data) {
            bot_print!(PRT_FATAL, "Unable to open file: {}\n", filename);
            return;
        }
        bot_print!(PRT_MESSAGE, "\nroute cache written to {}\n", filename);
        bot_print!(PRT_MESSAGE, "written {} bytes of routing cache\n", totalsize);
    }

    /// `AAS_ReadCache`: one cache from a `.rcd` file at `*ofs`.
    ///
    /// Fix: C locates the reachability bytes 2 bytes before where
    /// `AAS_AllocRoutingCache` (and thus the writer) put them; this reads
    /// them from the written position.
    fn read_cache(data: &[u8], ofs: &mut usize) -> Option<RoutingCache> {
        let b = *ofs;
        let size = read_i32(data, b + 8)?;
        if size < ROUTINGCACHE_HEADER_SIZE as i32 {
            return None;
        }
        let block = data.get(b..b + size as usize)?;
        let n = (size as usize - ROUTINGCACHE_HEADER_SIZE) / 3;
        let traveltimes = (0..n)
            .map(|k| {
                let o = ROUTINGCACHE_TRAVELTIMES_OFS + 2 * k;
                u16::from_le_bytes([block[o], block[o + 1]])
            })
            .collect();
        let ro = ROUTINGCACHE_HEADER_SIZE + 2 * n;
        let cache = RoutingCache {
            kind: block[0],
            time: read_f32(block, 4)?,
            size,
            cluster: read_i32(block, 12)?,
            areanum: read_i32(block, 16)?,
            origin: Vec3([read_f32(block, 20)?, read_f32(block, 24)?, read_f32(block, 28)?]),
            starttraveltime: read_f32(block, 32)?,
            travelflags: read_i32(block, 36)?,
            reachabilities: block[ro..ro + n].to_vec(),
            traveltimes,
            ..Default::default()
        };
        *ofs += size as usize;
        Some(cache)
    }

    /// `AAS_ReadRouteCache`: loads `maps/<map>.rcd` if it matches the
    /// loaded AAS file.
    ///
    /// Fixes: the loaded caches are added to the least-recently-used list
    /// and charged to the cache budget (C left their file-stored list
    /// pointers in place, which later unlinking followed); caches with an
    /// out-of-range cluster or area are rejected.
    pub fn read_route_cache(&mut self, imp: &mut dyn BotImport) -> bool {
        let filename = format!("maps/{}.rcd", self.mapname);
        let Some(data) = imp.read_file(&filename) else {
            return false;
        };
        let h: Vec<i32> = (0..8).filter_map(|k| read_i32(&data, k * 4)).collect();
        if h.len() < 8 || h[0] != RCID {
            // ioq3 fix: the file name argument was missing
            bot_print!(PRT_FATAL, "{} is not a route cache dump\n", filename);
            return false;
        }
        if h[1] != RCVERSION {
            bot_print!(PRT_FATAL, "route cache dump has wrong version {}, should be {}\n", h[1], RCVERSION);
            return false;
        }
        if h[2] != self.numareas() || h[3] != self.numclusters() {
            return false;
        }
        if h[4] != crc_process_string(&areas_bytes(&self.areas)) as i32
            || h[5] != crc_process_string(&clusters_bytes(&self.clusters)) as i32
        {
            return false;
        }
        let mut ofs = ROUTECACHEHEADER_SIZE;
        for k in 0..h[6].max(0) + h[7].max(0) {
            let Some(mut cache) = Self::read_cache(&data, &mut ofs) else {
                break;
            };
            let is_portal = k < h[6];
            if cache.areanum <= 0 || cache.areanum >= self.numareas() {
                continue;
            }
            // the list the cache goes into: (cluster, cluster area) or the
            // portal cache list of its area
            let list = if is_portal {
                if cache.traveltimes.len() != self.portals.len() {
                    continue;
                }
                cache.kind = CACHETYPE_PORTAL;
                None
            } else {
                if cache.cluster <= 0 || cache.cluster >= self.numclusters() {
                    continue;
                }
                let cluster = self.clusters[cache.cluster as usize];
                let can = self.cluster_area_num(cache.cluster, cache.areanum);
                if can < 0 || can >= cluster.numareas || cache.traveltimes.len() != cluster.numreachabilityareas as usize {
                    continue;
                }
                cache.kind = CACHETYPE_AREA;
                Some((cache.cluster as usize, can as usize))
            };
            let areanum = cache.areanum as usize;
            let oldhead = match list {
                None => self.route.portalcache[areanum],
                Some((c, a)) => self.route.clusterareacache[c][a],
            };
            cache.next = oldhead;
            cache.prev = None;
            self.route.routingcachesize += cache.size;
            let idx = self.store_cache(cache);
            if let Some(o) = oldhead {
                self.route.cache_mut(o).prev = Some(idx);
            }
            match list {
                None => self.route.portalcache[areanum] = Some(idx),
                Some((c, a)) => self.route.clusterareacache[c][a] = Some(idx),
            }
            self.link_cache(idx);
        }
        true
    }

    /// `AAS_InitReachabilityAreas`: for the reachabilities that pass over
    /// other areas (barrier/water jumps, walking off ledges, grapple), the
    /// areas they pass through.
    pub fn init_reachability_areas(&mut self) {
        let mut index = Vec::new();
        let mut list = Vec::with_capacity(self.reachability.len());
        for reach in &self.reachability {
            let areas: Vec<i32> = match reach.traveltype & TRAVELTYPE_MASK {
                TRAVEL_BARRIERJUMP | TRAVEL_WATERJUMP => {
                    let mut end = reach.start;
                    end[2] = reach.end[2];
                    self.trace_areas(reach.start, end, MAX_REACHABILITYPASSAREAS as i32).0
                }
                TRAVEL_WALKOFFLEDGE => {
                    let mut start = reach.end;
                    start[2] = reach.start[2];
                    self.trace_areas(start, reach.end, MAX_REACHABILITYPASSAREAS as i32).0
                }
                TRAVEL_GRAPPLEHOOK => self.trace_areas(reach.start, reach.end, MAX_REACHABILITYPASSAREAS as i32).0,
                _ => Vec::new(),
            };
            let n = areas.len().min(MAX_REACHABILITYPASSAREAS);
            list.push(ReachabilityAreas { firstarea: index.len() as i32, numareas: n as i32 });
            index.extend_from_slice(&areas[..n]);
        }
        self.route.reachabilityareas = list;
        self.route.reachabilityareaindex = index;
    }

    /// `AAS_InitRouting`: sets up all routing data for the loaded AAS file
    /// and reads the route cache file if there is one.
    pub fn init_routing(&mut self, imp: &mut dyn BotImport, libvars: &mut LibVars) {
        // drop caches from a previous map so the byte count starts at 0
        self.free_all_cluster_area_cache();
        self.free_all_portal_cache();
        self.route.caches.clear();
        self.route.free_slots.clear();
        self.route.oldestcache = None;
        self.route.newestcache = None;

        self.init_travel_flag_from_type();
        self.init_area_contents_travel_flags();
        self.init_routing_update();
        self.create_reversed_reachability();
        self.init_cluster_area_cache();
        self.init_portal_cache();
        self.calculate_area_travel_times();
        self.init_portal_max_travel_times();
        self.init_reachability_areas();
        self.route.numareacacheupdates = 0;
        self.route.numportalcacheupdates = 0;
        self.route.routingcachesize = 0;
        self.route.max_routingcachesize = 1024 * libvars.value("max_routingcache", "4096") as i32;
        self.read_route_cache(imp);
    }

    /// `AAS_FreeRoutingCaches`.
    pub fn free_routing_caches(&mut self) {
        self.free_all_cluster_area_cache();
        self.free_all_portal_cache();
        let r = &mut self.route;
        r.caches.clear();
        r.free_slots.clear();
        r.oldestcache = None;
        r.newestcache = None;
        r.routingcachesize = 0;
        r.areatraveltimes = Vec::new();
        r.portalmaxtraveltimes = Vec::new();
        r.reversedreachability = Vec::new();
        r.areaupdate = Vec::new();
        r.portalupdate = Vec::new();
        r.reachabilityareas = Vec::new();
        r.reachabilityareaindex = Vec::new();
        r.areacontentstravelflags = Vec::new();
    }

    /// Resets the per-frame routing update counter (the
    /// `aasworld.frameroutingupdates = 0` of `AAS_StartFrame`).
    pub fn routing_frame_reset(&mut self) {
        self.route.frameroutingupdates = 0;
    }

    /// `AAS_UpdateAreaRoutingCache`: fills an area cache by flooding
    /// backwards from its goal area over the reversed reachabilities,
    /// staying inside the cache's cluster.
    ///
    /// Fix: the travel times of the start update are all zero for any
    /// number of reversed links (C used a 128 entry array, overrun by
    /// areas with more incoming links).
    fn update_area_routing_cache(&mut self, cidx: usize) {
        self.route.numareacacheupdates += 1;
        let (cluster, goalarea, travelflags, starttraveltime) = {
            let c = self.route.cache(cidx);
            (c.cluster, c.areanum, c.travelflags, c.starttraveltime)
        };
        let numreachabilityareas = self.clusters[cluster as usize].numreachabilityareas;
        self.route.frameroutingupdates += 1;
        let badtravelflags = !travelflags;
        let clusterareanum = self.cluster_area_num(cluster, goalarea);
        if clusterareanum >= numreachabilityareas {
            return;
        }
        let start_tt = starttraveltime as u16;
        {
            let u = &mut self.route.areaupdate[clusterareanum as usize];
            u.areanum = goalarea;
            u.areatraveltimes = AreaTravelTimes::Zero;
            u.tmptraveltime = start_tt;
        }
        self.route.cache_mut(cidx).traveltimes[clusterareanum as usize] = start_tt;
        let mut queue = VecDeque::new();
        queue.push_back(clusterareanum as usize);
        while let Some(cu) = queue.pop_front() {
            self.route.areaupdate[cu].inlist = false;
            let cur = self.route.areaupdate[cu];
            let nlinks = self.route.reversedreachability[cur.areanum as usize].len();
            for i in 0..nlinks {
                let revlink = self.route.reversedreachability[cur.areanum as usize][i];
                let linknum = revlink.linknum;
                let reach = self.reachability[linknum as usize];
                if self.travel_flag_for_type(reach.traveltype) & badtravelflags != 0 {
                    continue;
                }
                if self.areasettings[reach.areanum as usize].areaflags & AREA_DISABLED != 0 {
                    continue;
                }
                if self.route.areacontentstravelflags[reach.areanum as usize] & badtravelflags != 0 {
                    continue;
                }
                let nextareanum = revlink.areanum;
                let nextcluster = self.areasettings[nextareanum as usize].cluster;
                if nextcluster > 0 && nextcluster != cluster {
                    continue;
                }
                let can = self.cluster_area_num(cluster, nextareanum);
                if can >= numreachabilityareas {
                    continue;
                }
                let through = match cur.areatraveltimes {
                    AreaTravelTimes::Zero => 0,
                    AreaTravelTimes::Reach(a, l) => self.route.areatraveltimes[a][l][i],
                };
                let t = cur.tmptraveltime.wrapping_add(through).wrapping_add(reach.traveltime);
                let firstreach = self.areasettings[nextareanum as usize].firstreachablearea;
                let c = self.route.cache_mut(cidx);
                let old = c.traveltimes[can as usize];
                if old == 0 || old > t {
                    c.traveltimes[can as usize] = t;
                    c.reachabilities[can as usize] = (linknum - firstreach) as u8;
                    let nu = &mut self.route.areaupdate[can as usize];
                    nu.areanum = nextareanum;
                    nu.tmptraveltime = t;
                    nu.areatraveltimes = AreaTravelTimes::Reach(nextareanum as usize, (linknum - firstreach) as usize);
                    if !nu.inlist {
                        nu.inlist = true;
                        queue.push_back(can as usize);
                    }
                }
            }
        }
    }

    /// `AAS_GetAreaRoutingCache`: the area cache of `clusternum` towards
    /// `areanum` for the given travel flags, computed if not cached yet.
    /// Returns the cache slot index.
    fn get_area_routing_cache(&mut self, clusternum: i32, areanum: i32, travelflags: i32) -> usize {
        let can = self.cluster_area_num(clusternum, areanum) as usize;
        let head = self.route.clusterareacache[clusternum as usize][can];
        let mut cur = head;
        while let Some(i) = cur {
            let c = self.route.cache(i);
            if c.travelflags == travelflags {
                break;
            }
            cur = c.next;
        }
        let idx = match cur {
            Some(i) => {
                self.unlink_cache(i);
                i
            }
            None => {
                let i = self.alloc_routing_cache(self.clusters[clusternum as usize].numreachabilityareas);
                let center = self.areas[areanum as usize].center;
                let c = self.route.cache_mut(i);
                c.cluster = clusternum;
                c.areanum = areanum;
                c.origin = center;
                c.starttraveltime = 1.0;
                c.travelflags = travelflags;
                c.prev = None;
                c.next = head;
                if let Some(h) = head {
                    self.route.cache_mut(h).prev = Some(i);
                }
                self.route.clusterareacache[clusternum as usize][can] = Some(i);
                self.update_area_routing_cache(i);
                i
            }
        };
        let time = self.time;
        let c = self.route.cache_mut(idx);
        c.time = time;
        c.kind = CACHETYPE_AREA;
        self.link_cache(idx);
        idx
    }

    /// `AAS_UpdatePortalRoutingCache`: fills a portal cache by flooding
    /// from the goal area over the clusters, portal to portal, using the
    /// area caches of each cluster.
    fn update_portal_routing_cache(&mut self, pidx: usize) {
        self.route.numportalcacheupdates += 1;
        let (pcluster, pareanum, ptravelflags, pstart) = {
            let c = self.route.cache(pidx);
            (c.cluster, c.areanum, c.travelflags, c.starttraveltime)
        };
        let start_tt = pstart as u16;
        let numportals = self.portals.len();
        {
            let u = &mut self.route.portalupdate[numportals];
            u.cluster = pcluster;
            u.areanum = pareanum;
            u.tmptraveltime = start_tt;
        }
        let clusternum = self.areasettings[pareanum as usize].cluster;
        if clusternum < 0 {
            self.route.cache_mut(pidx).traveltimes[(-clusternum) as usize] = start_tt;
        }
        let mut queue = VecDeque::new();
        queue.push_back(numportals);
        while let Some(cu) = queue.pop_front() {
            self.route.portalupdate[cu].inlist = false;
            let cur = self.route.portalupdate[cu];
            let cluster = self.clusters[cur.cluster as usize];
            let aidx = self.get_area_routing_cache(cur.cluster, cur.areanum, ptravelflags);
            for i in 0..cluster.numportals {
                let portalnum = self.portalindex[(cluster.firstportal + i) as usize];
                let portal = self.portals[portalnum as usize];
                if portal.areanum == cur.areanum {
                    continue;
                }
                let can = self.cluster_area_num(cur.cluster, portal.areanum);
                if can >= cluster.numreachabilityareas {
                    continue;
                }
                let mut t = self.route.cache(aidx).traveltimes[can as usize];
                if t == 0 {
                    continue;
                }
                t = t.wrapping_add(cur.tmptraveltime);
                let maxtt = self.route.portalmaxtraveltimes[portalnum as usize];
                let pc = self.route.cache_mut(pidx);
                let old = pc.traveltimes[portalnum as usize];
                if old == 0 || old > t {
                    pc.traveltimes[portalnum as usize] = t;
                    let nu = &mut self.route.portalupdate[portalnum as usize];
                    nu.cluster = if portal.frontcluster == cur.cluster { portal.backcluster } else { portal.frontcluster };
                    nu.areanum = portal.areanum;
                    // add the worst-case time through the portal area itself
                    nu.tmptraveltime = (t as i32 + maxtt) as u16;
                    if !nu.inlist {
                        nu.inlist = true;
                        queue.push_back(portalnum as usize);
                    }
                }
            }
        }
    }

    /// `AAS_GetPortalRoutingCache`: the portal cache towards `areanum` for
    /// the given travel flags, computed if not cached yet. Returns the
    /// cache slot index.
    fn get_portal_routing_cache(&mut self, clusternum: i32, areanum: i32, travelflags: i32) -> usize {
        let head = self.route.portalcache[areanum as usize];
        let mut cur = head;
        while let Some(i) = cur {
            let c = self.route.cache(i);
            if c.travelflags == travelflags {
                break;
            }
            cur = c.next;
        }
        let idx = match cur {
            Some(i) => {
                self.unlink_cache(i);
                i
            }
            None => {
                let i = self.alloc_routing_cache(self.numportals());
                let center = self.areas[areanum as usize].center;
                let c = self.route.cache_mut(i);
                c.cluster = clusternum;
                c.areanum = areanum;
                c.origin = center;
                c.starttraveltime = 1.0;
                c.travelflags = travelflags;
                c.prev = None;
                c.next = head;
                if let Some(h) = head {
                    self.route.cache_mut(h).prev = Some(i);
                }
                self.route.portalcache[areanum as usize] = Some(i);
                self.update_portal_routing_cache(i);
                i
            }
        };
        let time = self.time;
        let c = self.route.cache_mut(idx);
        c.time = time;
        c.kind = CACHETYPE_PORTAL;
        self.link_cache(idx);
        idx
    }

    /// Travel times and reachabilities of the area cache from `clusternum`
    /// towards `goalareanum` (computing it if needed), for tests and
    /// debugging.
    pub fn area_routing_cache_times(&mut self, clusternum: i32, goalareanum: i32, travelflags: i32) -> (Vec<u16>, Vec<u8>) {
        let i = self.get_area_routing_cache(clusternum, goalareanum, travelflags);
        let c = self.route.cache(i);
        (c.traveltimes.clone(), c.reachabilities.clone())
    }

    /// `AAS_AreaRouteToGoalArea`: the travel time from `areanum` (from
    /// `origin` inside it, if given) to `goalareanum`, and the number of
    /// the first reachability to take. `None` if there is no route.
    ///
    /// ioq3 fixes: areas without reachabilities have no route; the
    /// returned reachability starts at 0 instead of an uninitialized value
    /// (it stays 0 for a cross-cluster route asked without an origin).
    /// The C limit of 1 MB free memory becomes the `max_routingcache`
    /// byte budget.
    pub fn area_route_to_goal_area(
        &mut self,
        areanum: i32,
        origin: Option<Vec3>,
        goalareanum: i32,
        travelflags: i32,
    ) -> Option<(i32, i32)> {
        if !self.initialized {
            return None;
        }
        if areanum == goalareanum {
            return Some((1, 0));
        }
        if areanum <= 0 || areanum >= self.numareas() {
            if self.route.developer {
                bot_print!(PRT_ERROR, "AAS_AreaTravelTimeToGoalArea: areanum {} out of range\n", areanum);
            }
            return None;
        }
        if goalareanum <= 0 || goalareanum >= self.numareas() {
            if self.route.developer {
                bot_print!(PRT_ERROR, "AAS_AreaTravelTimeToGoalArea: goalareanum {} out of range\n", goalareanum);
            }
            return None;
        }
        if self.areasettings[areanum as usize].numreachableareas == 0
            || self.areasettings[goalareanum as usize].numreachableareas == 0
        {
            return None;
        }
        // keep the caches inside the budget
        while self.route.routingcachesize > self.route.max_routingcachesize {
            if !self.free_oldest_cache() {
                break;
            }
        }
        let mut travelflags = travelflags;
        if self.areasettings[areanum as usize].contents & AREACONTENTS_DONOTENTER != 0
            || self.areasettings[goalareanum as usize].contents & AREACONTENTS_DONOTENTER != 0
        {
            travelflags |= TFL_DONOTENTER;
        }
        let mut clusternum = self.areasettings[areanum as usize].cluster;
        let mut goalclusternum = self.areasettings[goalareanum as usize].cluster;
        // a portal of the other area's cluster counts as inside it
        if clusternum < 0 && goalclusternum > 0 {
            let portal = &self.portals[(-clusternum) as usize];
            if portal.frontcluster == goalclusternum || portal.backcluster == goalclusternum {
                clusternum = goalclusternum;
            }
        } else if clusternum > 0 && goalclusternum < 0 {
            let portal = &self.portals[(-goalclusternum) as usize];
            if portal.frontcluster == clusternum || portal.backcluster == clusternum {
                goalclusternum = clusternum;
            }
        }
        // same cluster: route inside it (a shorter route through other
        // clusters is ignored, as in C)
        if clusternum > 0 && goalclusternum > 0 && clusternum == goalclusternum {
            let aidx = self.get_area_routing_cache(clusternum, goalareanum, travelflags);
            let can = self.cluster_area_num(clusternum, areanum);
            if can >= self.clusters[clusternum as usize].numreachabilityareas {
                return None;
            }
            let c = self.route.cache(aidx);
            let tt = c.traveltimes[can as usize];
            if tt != 0 {
                let reachnum = self.areasettings[areanum as usize].firstreachablearea + c.reachabilities[can as usize] as i32;
                let Some(origin) = origin else {
                    return Some((tt as i32, reachnum));
                };
                let start = self.reachability[reachnum as usize].start;
                return Some((tt as i32 + self.area_travel_time(areanum, origin, start) as i32, reachnum));
            }
        }
        let clusternum = self.areasettings[areanum as usize].cluster;
        let mut goalclusternum = self.areasettings[goalareanum as usize].cluster;
        // a portal goal is taken to be in its front cluster
        if goalclusternum < 0 {
            goalclusternum = self.portals[(-goalclusternum) as usize].frontcluster;
        }
        let pidx = self.get_portal_routing_cache(goalclusternum, goalareanum, travelflags);
        if clusternum < 0 {
            let c = self.route.cache(pidx);
            let tt = c.traveltimes[(-clusternum) as usize];
            let reachnum =
                self.areasettings[areanum as usize].firstreachablearea + c.reachabilities[(-clusternum) as usize] as i32;
            return Some((tt as i32, reachnum));
        }
        let mut besttime: u16 = 0;
        let mut bestreachnum = -1;
        let mut reachnum = 0;
        let cluster = self.clusters[clusternum as usize];
        for i in 0..cluster.numportals {
            let portalnum = self.portalindex[(cluster.firstportal + i) as usize];
            let ptt = self.route.cache(pidx).traveltimes[portalnum as usize];
            if ptt == 0 {
                continue;
            }
            let portalarea = self.portals[portalnum as usize].areanum;
            let aidx = self.get_area_routing_cache(clusternum, portalarea, travelflags);
            let can = self.cluster_area_num(clusternum, areanum);
            if can >= cluster.numreachabilityareas {
                continue;
            }
            let c = self.route.cache(aidx);
            let att = c.traveltimes[can as usize];
            if att == 0 {
                continue;
            }
            let areareach = c.reachabilities[can as usize];
            let mut t = ptt.wrapping_add(att);
            // the exact time through the portal area isn't known (it
            // depends on the entry reachability), so use the worst case
            t = (t as i32 + self.route.portalmaxtraveltimes[portalnum as usize]) as u16;
            if let Some(origin) = origin {
                reachnum = self.areasettings[areanum as usize].firstreachablearea + areareach as i32;
                let start = self.reachability[reachnum as usize].start;
                t = t.wrapping_add(self.area_travel_time(areanum, origin, start));
            }
            if besttime == 0 || t < besttime {
                bestreachnum = reachnum;
                besttime = t;
            }
        }
        if bestreachnum < 0 {
            return None;
        }
        Some((besttime as i32, bestreachnum))
    }

    /// `AAS_AreaTravelTimeToGoalArea`: the travel time, 0 if unreachable.
    pub fn area_travel_time_to_goal_area(&mut self, areanum: i32, origin: Option<Vec3>, goalareanum: i32, travelflags: i32) -> i32 {
        self.area_route_to_goal_area(areanum, origin, goalareanum, travelflags).map_or(0, |(t, _)| t)
    }

    /// `AAS_AreaReachabilityToGoalArea`: the first reachability to take, 0
    /// if unreachable.
    pub fn area_reachability_to_goal_area(&mut self, areanum: i32, origin: Option<Vec3>, goalareanum: i32, travelflags: i32) -> i32 {
        self.area_route_to_goal_area(areanum, origin, goalareanum, travelflags).map_or(0, |(_, r)| r)
    }

    /// `AAS_PredictRoute`: follows the route towards the goal area until
    /// one of the stop events happens. Returns whether the goal (or a stop
    /// event) was reached, and the prediction.
    ///
    /// As in C, the time of every step is measured from `origin` in
    /// `areanum` rather than from the current position, and `numareas` is
    /// not filled in.
    #[allow(clippy::too_many_arguments)]
    pub fn predict_route(
        &mut self,
        areanum: i32,
        origin: Vec3,
        goalareanum: i32,
        travelflags: i32,
        maxareas: i32,
        maxtime: i32,
        stopevent: i32,
        stopcontents: i32,
        stoptfl: i32,
        stopareanum: i32,
    ) -> (bool, AasPredictRoute) {
        let mut route = AasPredictRoute {
            stopevent: RSE_NONE,
            endarea: goalareanum,
            endcontents: 0,
            endtravelflags: 0,
            endpos: origin,
            time: 0,
            numareas: 0,
        };
        let mut curareanum = areanum;
        let mut curorigin = origin;
        let mut i = 0;
        while curareanum != goalareanum && (maxareas == 0 || i < maxareas) && i < self.numareas() {
            let reachnum = self.area_reachability_to_goal_area(curareanum, Some(curorigin), goalareanum, travelflags);
            if reachnum == 0 {
                route.stopevent = RSE_NOROUTE;
                return (false, route);
            }
            let reach = self.reachability[reachnum as usize];
            let steptime = |w: &Self| w.area_travel_time(areanum, origin, reach.start) as i32 + reach.traveltime as i32;
            if stopevent & RSE_USETRAVELTYPE != 0 {
                if self.travel_flag_for_type(reach.traveltype) & stoptfl != 0 {
                    route.stopevent = RSE_USETRAVELTYPE;
                    route.endarea = curareanum;
                    route.endcontents = self.areasettings[curareanum as usize].contents;
                    route.endtravelflags = self.travel_flag_for_type(reach.traveltype);
                    route.endpos = reach.start;
                    return (true, route);
                }
                let ctfl = self.route.areacontentstravelflags[reach.areanum as usize];
                if ctfl & stoptfl != 0 {
                    route.stopevent = RSE_USETRAVELTYPE;
                    route.endarea = reach.areanum;
                    route.endcontents = self.areasettings[reach.areanum as usize].contents;
                    route.endtravelflags = ctfl;
                    route.endpos = reach.end;
                    route.time += steptime(self);
                    return (true, route);
                }
            }
            let ra = self.route.reachabilityareas[reachnum as usize];
            for j in 0..=ra.numareas {
                let testareanum = if j >= ra.numareas {
                    reach.areanum
                } else {
                    self.route.reachabilityareaindex[(ra.firstarea + j) as usize]
                };
                let contents = self.areasettings[testareanum as usize].contents;
                if stopevent & RSE_ENTERCONTENTS != 0 && contents & stopcontents != 0 {
                    route.stopevent = RSE_ENTERCONTENTS;
                    route.endarea = testareanum;
                    route.endcontents = contents;
                    route.endpos = reach.end;
                    route.time += steptime(self);
                    return (true, route);
                }
                if stopevent & RSE_ENTERAREA != 0 && testareanum == stopareanum {
                    route.stopevent = RSE_ENTERAREA;
                    route.endarea = testareanum;
                    route.endcontents = contents;
                    route.endpos = reach.start;
                    return (true, route);
                }
            }
            route.time += steptime(self);
            route.endarea = reach.areanum;
            route.endcontents = self.areasettings[reach.areanum as usize].contents;
            route.endtravelflags = self.travel_flag_for_type(reach.traveltype);
            route.endpos = reach.end;
            curareanum = reach.areanum;
            curorigin = reach.end;
            if maxtime != 0 && route.time > maxtime {
                break;
            }
            i += 1;
        }
        (curareanum == goalareanum, route)
    }

    /// `AAS_BridgeWalkable`: unimplemented in C, always false.
    pub fn bridge_walkable(&self, _areanum: i32) -> bool {
        false
    }

    /// `AAS_ReachabilityFromNum`: a copy of reachability `num`, or an empty
    /// one if out of range or not initialized.
    pub fn reachability_from_num(&self, num: i32) -> AasReachability {
        if !self.initialized || num < 0 || num >= self.reachabilitysize() {
            return AasReachability::default();
        }
        self.reachability[num as usize]
    }

    /// `AAS_NextAreaReachability`: iterates the reachabilities of an area;
    /// pass 0 to get the first, 0 is returned after the last.
    pub fn next_area_reachability(&self, areanum: i32, reachnum: i32) -> i32 {
        if !self.initialized {
            return 0;
        }
        if areanum <= 0 || areanum >= self.numareas() {
            bot_print!(PRT_ERROR, "AAS_NextAreaReachability: areanum {} out of range\n", areanum);
            return 0;
        }
        let s = &self.areasettings[areanum as usize];
        if reachnum == 0 {
            return s.firstreachablearea;
        }
        if reachnum < s.firstreachablearea {
            bot_print!(PRT_FATAL, "AAS_NextAreaReachability: reachnum < settings->firstreachableara");
            return 0;
        }
        let reachnum = reachnum + 1;
        if reachnum >= s.firstreachablearea + s.numreachableareas {
            return 0;
        }
        reachnum
    }

    /// `AAS_NextModelReachability`: the next elevator or func_bobbing
    /// reachability after `num` that uses inline model `modelnum`.
    pub fn next_model_reachability(&self, num: i32, modelnum: i32) -> i32 {
        let num = if num <= 0 {
            1
        } else if num >= self.reachabilitysize() {
            return 0;
        } else {
            num + 1
        };
        for i in num..self.reachabilitysize() {
            let r = &self.reachability[i as usize];
            match r.traveltype & TRAVELTYPE_MASK {
                TRAVEL_ELEVATOR if r.facenum == modelnum => return i,
                TRAVEL_FUNCBOB if r.facenum & 0x0000_FFFF == modelnum => return i,
                _ => {}
            }
        }
        0
    }

    /// `AAS_RandomGoalArea`: a random area reachable from `areanum`, with a
    /// position on its floor (or its center for a swim area).
    ///
    /// `rand()` is replaced by `Q_random` on [`RouteState::randomseed`];
    /// the C `Log_Write` for an area center in solid is dropped.
    pub fn random_goal_area(&mut self, imp: &mut dyn BotImport, areanum: i32, travelflags: i32) -> Option<(i32, Vec3)> {
        if areanum < 0 || areanum >= self.numareas() || self.areasettings[areanum as usize].numreachableareas == 0 {
            return None;
        }
        let numareas = self.numareas();
        let mut n = (numareas as f32 * q_random(&mut self.route.randomseed)) as i32;
        for _ in 0..numareas {
            if n <= 0 || n >= numareas {
                n = 1;
            }
            if self.areasettings[n as usize].numreachableareas != 0 {
                let center = self.areas[areanum as usize].center;
                let t = self.area_travel_time_to_goal_area(areanum, Some(center), n, travelflags);
                if t > 0 {
                    let goalcenter = self.areas[n as usize].center;
                    if self.areasettings[n as usize].areaflags & AREA_LIQUID != 0 {
                        return Some((n, goalcenter));
                    }
                    let start = goalcenter;
                    let mut end = start;
                    end[2] -= 300.0;
                    let trace = self.trace_client_bbox(imp, start, end, PRESENCE_CROUCH, -1);
                    if trace.startsolid == 0
                        && trace.fraction < 1.0
                        && self.point_area_num(trace.endpos) == n
                        && self.area_ground_face_area(n) > 300.0
                    {
                        return Some((n, trace.endpos));
                    }
                }
            }
            n += 1;
        }
        None
    }

    /// `AAS_AreaVisible`: unimplemented in C, always false.
    pub fn area_visible(&self, _srcarea: i32, _destarea: i32) -> bool {
        false
    }

    /// `AAS_NearestHideArea`: the closest area (by travel time, avoiding
    /// the enemy) not visible from the enemy's area. Since
    /// [`area_visible`](Self::area_visible) is always false, that is the
    /// first area the search reaches. 0 if none.
    ///
    /// Fixes: C indexed `areaupdate` (sized for the largest cluster) by
    /// area number, and kept a `hidetraveltimes` array sized for the first
    /// map loaded; both are sized by the current area count here.
    #[allow(clippy::too_many_arguments)]
    pub fn nearest_hide_area(
        &mut self,
        _srcnum: i32,
        origin: Vec3,
        areanum: i32,
        _enemynum: i32,
        enemyorigin: Vec3,
        enemyareanum: i32,
        travelflags: i32,
    ) -> i32 {
        let numareas = self.areas.len();
        if areanum <= 0 || areanum as usize >= numareas {
            return 0;
        }
        self.route.hidetraveltimes.clear();
        self.route.hidetraveltimes.resize(numareas, 0);
        self.route.hideupdate.clear();
        self.route.hideupdate.resize(numareas, RoutingUpdate::default());
        let mut besttraveltime: u16 = 0;
        let mut bestarea = 0;
        // the start is assumed to be visible to the enemy
        let start_visible = true;
        let badtravelflags = !travelflags;
        {
            let u = &mut self.route.hideupdate[areanum as usize];
            u.areanum = areanum;
            u.start = origin;
            u.tmptraveltime = 0;
        }
        let mut queue = VecDeque::new();
        queue.push_back(areanum as usize);
        while let Some(cu) = queue.pop_front() {
            self.route.hideupdate[cu].inlist = false;
            let cur = self.route.hideupdate[cu];
            let s = self.areasettings[cur.areanum as usize];
            for r in 0..s.numreachableareas {
                let reach = self.reachability[(s.firstreachablearea + r) as usize];
                if self.travel_flag_for_type(reach.traveltype) & badtravelflags != 0 {
                    continue;
                }
                if self.route.areacontentstravelflags[reach.areanum as usize] & badtravelflags != 0 {
                    continue;
                }
                let nextareanum = reach.areanum;
                if nextareanum == enemyareanum {
                    continue;
                }
                let mut t = cur
                    .tmptraveltime
                    .wrapping_add(self.area_travel_time(cur.areanum, cur.start, reach.start))
                    .wrapping_add(reach.traveltime);
                // distance from the enemy to the path segment (or to its
                // end if the projection falls outside it)
                let p = self.project_point_onto_vector(enemyorigin, cur.start, reach.end);
                let outside = (0..3).any(|j| {
                    (p[j] > cur.start[j] && p[j] > reach.end[j]) || (p[j] < cur.start[j] && p[j] < reach.end[j])
                });
                let v2 = if outside { enemyorigin - reach.end } else { enemyorigin - p };
                let dist2 = v2.length();
                // never pass right by the enemy
                if dist2 < 40.0 {
                    continue;
                }
                let dist1 = (enemyorigin - cur.start).length();
                if dist2 < dist1 {
                    t = ((t as f32 + (dist1 - dist2) * 10.0) as i32) as u16;
                }
                if !start_visible && self.area_visible(enemyareanum, nextareanum) {
                    continue;
                }
                if besttraveltime != 0 && t >= besttraveltime {
                    continue;
                }
                let old = self.route.hidetraveltimes[nextareanum as usize];
                if old == 0 || old > t {
                    if !self.area_visible(enemyareanum, nextareanum) {
                        besttraveltime = t;
                        bestarea = nextareanum;
                    }
                    self.route.hidetraveltimes[nextareanum as usize] = t;
                    let nu = &mut self.route.hideupdate[nextareanum as usize];
                    nu.areanum = nextareanum;
                    nu.tmptraveltime = t;
                    nu.start = reach.end;
                    if !nu.inlist {
                        nu.inlist = true;
                        queue.push_back(nextareanum as usize);
                    }
                }
            }
        }
        bestarea
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Three areas in a row in one cluster, walk reachabilities both ways:
    /// 1 <-> 2 <-> 3.
    pub(crate) fn line_world() -> AasWorld {
        let mut w = AasWorld::default();
        let center = |x: f32| Vec3::new(x, 0.0, 0.0);
        w.areas = (0..4)
            .map(|i| AasArea { areanum: i, center: center(i as f32 * 100.0), ..Default::default() })
            .collect();
        let reach = |from: i32, to: i32| AasReachability {
            areanum: to,
            start: center((from as f32 * 100.0 + to as f32 * 100.0) / 2.0),
            end: center((from as f32 * 100.0 + to as f32 * 100.0) / 2.0),
            traveltype: TRAVEL_WALK,
            traveltime: 10,
            ..Default::default()
        };
        // reachability 0 is the dummy
        w.reachability = vec![AasReachability::default(), reach(1, 2), reach(2, 1), reach(2, 3), reach(3, 2)];
        let settings = |num: i32, first: i32, n: i32| AasAreaSettings {
            presencetype: PRESENCE_NORMAL,
            areaflags: AREA_GROUNDED,
            cluster: 1,
            clusterareanum: num - 1,
            firstreachablearea: first,
            numreachableareas: n,
            ..Default::default()
        };
        w.areasettings = vec![AasAreaSettings::default(), settings(1, 1, 1), settings(2, 2, 2), settings(3, 4, 1)];
        w.clusters = vec![
            AasCluster::default(),
            AasCluster { numareas: 3, numreachabilityareas: 3, numportals: 0, firstportal: 0 },
        ];
        w.portals = vec![AasPortal::default()];
        w.portalindex = vec![0];
        w.initialized = true;
        w
    }

    struct NoImport;
    impl BotImport for NoImport {
        fn trace(&mut self, _: Vec3, _: Vec3, _: Vec3, end: Vec3, _: i32, _: i32) -> crate::BspTrace {
            crate::BspTrace { fraction: 1.0, endpos: end, ..Default::default() }
        }
        fn entity_trace(&mut self, _: Vec3, _: Vec3, _: Vec3, end: Vec3, _: i32, _: i32) -> crate::BspTrace {
            crate::BspTrace { fraction: 1.0, endpos: end, ..Default::default() }
        }
        fn point_contents(&mut self, _: Vec3) -> i32 {
            0
        }
        fn in_pvs(&mut self, _: Vec3, _: Vec3) -> bool {
            true
        }
        fn bsp_entity_data(&mut self) -> String {
            String::new()
        }
        fn bsp_model_mins_maxs_origin(&mut self, _: i32, _: Vec3) -> (Vec3, Vec3, Vec3) {
            Default::default()
        }
        fn bot_client_command(&mut self, _: i32, _: &str) {}
        fn read_file(&mut self, _: &str) -> Option<Vec<u8>> {
            None
        }
        fn write_file(&mut self, _: &str, _: &[u8]) -> bool {
            false
        }
    }

    fn init(w: &mut AasWorld) {
        let mut lv = LibVars::new();
        w.init_routing(&mut NoImport, &mut lv);
    }

    #[test]
    fn travel_flags() {
        let mut w = AasWorld::default();
        w.init_travel_flag_from_type();
        assert_eq!(w.travel_flag_for_type(TRAVEL_WALK), TFL_WALK);
        assert_eq!(w.travel_flag_for_type(TRAVEL_JUMPPAD), TFL_JUMPPAD);
        assert_eq!(w.travel_flag_for_type(TRAVEL_FUNCBOB), TFL_FUNCBOB);
        assert_eq!(w.travel_flag_for_type(0), TFL_INVALID);
        assert_eq!(w.travel_flag_for_type(25), TFL_INVALID);
        assert_eq!(w.travel_flag_for_type(TRAVEL_JUMP | TRAVELFLAG_NOTTEAM1), TFL_JUMP | TFL_NOTTEAM1);
        assert_eq!(w.travel_flag_for_type(TRAVEL_JUMP | TRAVELFLAG_NOTTEAM2), TFL_JUMP | TFL_NOTTEAM2);
    }

    #[test]
    fn contents_travel_flags() {
        let mut w = line_world();
        w.areasettings[2].contents = AREACONTENTS_WATER | AREACONTENTS_DONOTENTER;
        w.areasettings[3].contents = AREACONTENTS_LAVA;
        w.areasettings[3].areaflags |= AREA_BRIDGE;
        w.init_area_contents_travel_flags();
        assert_eq!(w.area_contents_travel_flags(1), TFL_AIR);
        assert_eq!(w.area_contents_travel_flags(2), TFL_WATER | TFL_DONOTENTER);
        assert_eq!(w.area_contents_travel_flags(3), TFL_LAVA | TFL_BRIDGE);
    }

    #[test]
    fn crc() {
        // CRC-16/CCITT-FALSE check value
        assert_eq!(crc_process_string(b"123456789"), 0x29b1);
    }

    #[test]
    fn route_in_cluster() {
        let mut w = line_world();
        init(&mut w);
        assert_eq!(w.route.max_routingcachesize, 4096 * 1024);
        // reversed links: area 2 is entered from 1 and 3
        assert_eq!(w.route.reversedreachability[2].len(), 2);
        assert_eq!(w.area_travel_time_to_goal_area(1, None, 1, TFL_DEFAULT), 1);
        // 1 -> 2: start time 1 + reach 10
        assert_eq!(w.area_travel_time_to_goal_area(1, None, 2, TFL_DEFAULT), 11);
        assert_eq!(w.area_reachability_to_goal_area(1, None, 2, TFL_DEFAULT), 1);
        // 1 -> 3: 1 + 10 (2->3) + 33 (100 units across area 2) + 10 (1->2)
        assert_eq!(w.area_travel_time_to_goal_area(1, None, 3, TFL_DEFAULT), 54);
        assert_eq!(w.area_reachability_to_goal_area(3, None, 1, TFL_DEFAULT), 4);
        // with an origin, the walk to the reachability start is added:
        // 50 units * 0.33 = 16
        assert_eq!(w.area_travel_time_to_goal_area(1, Some(Vec3::new(100.0, 0.0, 0.0)), 2, TFL_DEFAULT), 11 + 16);
        // walking not allowed
        assert_eq!(w.area_travel_time_to_goal_area(1, None, 3, TFL_DEFAULT & !TFL_WALK), 0);
        // one area cache per (goal, travel flags), plus the portal cache
        // the failed in-cluster route fell back to
        assert_eq!(w.route.num_caches(), 5);
        assert_eq!(w.route.routingcachesize, 4 * (64 + 3 * 3) + (64 + 3));
        // disabling area 2 cuts the route and drops the caches
        assert_eq!(w.enable_routing_area(2, 0), 1);
        assert_eq!(w.route.num_caches(), 0);
        assert_eq!(w.route.routingcachesize, 0);
        assert_eq!(w.enable_routing_area(2, -1), 0);
        assert_eq!(w.area_travel_time_to_goal_area(1, None, 3, TFL_DEFAULT), 0);
        w.enable_routing_area(2, 1);
        assert_eq!(w.area_travel_time_to_goal_area(1, None, 3, TFL_DEFAULT), 54);
    }

    #[test]
    fn predict_route_and_iterators() {
        let mut w = line_world();
        init(&mut w);
        let (ok, r) = w.predict_route(1, Vec3::new(100.0, 0.0, 0.0), 3, TFL_DEFAULT, 0, 0, RSE_NONE, 0, 0, 0);
        assert!(ok);
        assert_eq!(r.endarea, 3);
        assert_eq!(r.endpos, Vec3::new(250.0, 0.0, 0.0));
        let (ok, r) = w.predict_route(1, Vec3::new(100.0, 0.0, 0.0), 3, TFL_DEFAULT, 0, 0, RSE_ENTERAREA, 0, 0, 2);
        assert!(ok);
        assert_eq!(r.stopevent, RSE_ENTERAREA);
        assert_eq!(r.endarea, 2);
        assert_eq!(w.next_area_reachability(2, 0), 2);
        assert_eq!(w.next_area_reachability(2, 2), 3);
        assert_eq!(w.next_area_reachability(2, 3), 0);
        assert_eq!(w.reachability_from_num(3).areanum, 3);
        assert_eq!(w.reachability_from_num(99), AasReachability::default());
    }

    #[test]
    fn cache_budget_eviction() {
        let mut w = line_world();
        init(&mut w);
        w.route.max_routingcachesize = 1;
        w.area_travel_time_to_goal_area(1, None, 2, TFL_DEFAULT);
        w.area_travel_time_to_goal_area(1, None, 3, TFL_DEFAULT);
        // the first cache was evicted before the second route
        assert_eq!(w.route.num_caches(), 1);
        assert_eq!(w.route.routingcachesize, 64 + 9);
    }

    /// Routing on the retail q3dm17 AAS file: following the returned
    /// reachabilities hop by hop reaches the goal, and the remaining
    /// travel time shrinks along the way.
    #[test]
    fn q3dm17_routes() {
        let Some(mut imp) = crate::aas::file::tests::pak_import() else { return };
        let mut w = AasWorld { mapname: "q3dm17".into(), ..Default::default() };
        assert_eq!(w.load_aas_file(&mut imp, "maps/q3dm17.aas", None), crate::BLERR_NOERROR);
        w.init_routing(&mut imp, &mut LibVars::new());
        w.initialized = true;
        let numareas = w.areas.len() as i32;
        let reach_areas: Vec<i32> = (1..numareas).filter(|&a| w.areasettings[a as usize].numreachableareas > 0).collect();
        assert!(reach_areas.len() > 100);
        let mut routed = 0;
        for (k, &start) in reach_areas.iter().enumerate().step_by(37) {
            let goal = reach_areas[(k * 7919 + 13) % reach_areas.len()];
            if goal == start {
                continue;
            }
            let Some((t, _)) = w.area_route_to_goal_area(start, None, goal, TFL_DEFAULT) else {
                continue;
            };
            routed += 1;
            let mut cur = start;
            let mut prev_t = t;
            for _ in 0..numareas {
                if cur == goal {
                    break;
                }
                let (t, reachnum) = w.area_route_to_goal_area(cur, None, goal, TFL_DEFAULT).expect("route continues");
                assert!(t <= prev_t || w.areasettings[cur as usize].cluster < 0, "{start}->{goal}: {t} > {prev_t}");
                prev_t = t;
                let s = w.areasettings[cur as usize];
                assert!(reachnum >= s.firstreachablearea && reachnum < s.firstreachablearea + s.numreachableareas);
                cur = w.reachability[reachnum as usize].areanum;
            }
            assert_eq!(cur, goal, "route {start}->{goal} doesn't arrive");
            let (ok, pr) = w.predict_route(start, w.areas[start as usize].center, goal, TFL_DEFAULT, 0, 0, RSE_NONE, 0, 0, 0);
            assert!(ok && pr.endarea == goal);
        }
        assert!(routed > 10);
        assert!(w.route.routingcachesize > 0 && w.route.routingcachesize <= w.route.max_routingcachesize);
        let goals = w.alternative_route_goals(
            w.areas[reach_areas[0] as usize].center,
            reach_areas[0],
            Vec3::ZERO,
            reach_areas[reach_areas.len() / 2],
            TFL_DEFAULT,
            8,
            ALTROUTEGOAL_ALL,
        );
        assert!(goals.len() <= 8);
    }

    #[test]
    fn route_cache_roundtrip() {
        struct MemFs(Option<Vec<u8>>);
        impl BotImport for MemFs {
            fn trace(&mut self, a: Vec3, b: Vec3, c: Vec3, d: Vec3, e: i32, f: i32) -> crate::BspTrace {
                NoImport.trace(a, b, c, d, e, f)
            }
            fn entity_trace(&mut self, a: Vec3, b: Vec3, c: Vec3, d: Vec3, e: i32, f: i32) -> crate::BspTrace {
                NoImport.entity_trace(a, b, c, d, e, f)
            }
            fn point_contents(&mut self, _: Vec3) -> i32 {
                0
            }
            fn in_pvs(&mut self, _: Vec3, _: Vec3) -> bool {
                true
            }
            fn bsp_entity_data(&mut self) -> String {
                String::new()
            }
            fn bsp_model_mins_maxs_origin(&mut self, _: i32, _: Vec3) -> (Vec3, Vec3, Vec3) {
                Default::default()
            }
            fn bot_client_command(&mut self, _: i32, _: &str) {}
            fn read_file(&mut self, name: &str) -> Option<Vec<u8>> {
                assert_eq!(name, "maps/test.rcd");
                self.0.clone()
            }
            fn write_file(&mut self, _: &str, data: &[u8]) -> bool {
                self.0 = Some(data.to_vec());
                true
            }
        }
        let mut w = line_world();
        w.mapname = "test".into();
        let mut fs = MemFs(None);
        w.init_routing(&mut fs, &mut LibVars::new());
        w.area_travel_time_to_goal_area(1, None, 3, TFL_DEFAULT);
        let before = w.area_routing_cache_times(1, 3, TFL_DEFAULT);
        w.write_route_cache(&mut fs);
        let data = fs.0.clone().unwrap();
        assert_eq!(data.len(), 32 + 64 + 9);
        assert_eq!(&data[0..4], b"MERC");

        let mut w2 = line_world();
        w2.mapname = "test".into();
        w2.init_routing(&mut fs, &mut LibVars::new());
        assert_eq!(w2.route.num_caches(), 1);
        assert_eq!(w2.route.routingcachesize, 64 + 9);
        assert_eq!(w2.area_routing_cache_times(1, 3, TFL_DEFAULT), before);
        assert_eq!(w2.route.numareacacheupdates, 0);
    }
}
