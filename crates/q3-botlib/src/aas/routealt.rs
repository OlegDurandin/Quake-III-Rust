//! Alternative route goals.
//!
//! Port of `code/botlib/be_aas_routealt.c`. Areas that are roughly "between"
//! a start and a goal (not much further from the start than the goal is,
//! and clearly closer to the goal than the start is) are grouped into
//! connected patches; the area nearest the middle of each patch becomes a
//! waypoint for an alternative route.

use q3_shared::math::Vec3;

use super::*;

/// `midrangearea_t`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MidRangeArea {
    pub valid: bool,
    pub starttime: u16,
    pub goaltime: u16,
}

/// The file-scope globals of `be_aas_routealt.c`.
#[derive(Default)]
pub struct RouteAltState {
    /// `midrangeareas`, one per area.
    pub midrangeareas: Vec<MidRangeArea>,
    /// `clusterareas`: the areas of the patch being flooded.
    pub clusterareas: Vec<i32>,
}

impl AasWorld {
    /// `AAS_AltRoutingFloodCluster_r`: collects the mid-range areas
    /// connected to `areanum` through faces, removing them from the
    /// mid-range set.
    fn alt_routing_flood_cluster_r(&mut self, areanum: i32) {
        self.routealt.clusterareas.push(areanum);
        self.routealt.midrangeareas[areanum as usize].valid = false;
        let area = self.areas[areanum as usize];
        for i in 0..area.numfaces {
            let facenum = self.faceindex[(area.firstface + i) as usize].unsigned_abs() as usize;
            let face = &self.faces[facenum];
            let otherareanum = if face.frontarea == areanum { face.backarea } else { face.frontarea };
            if otherareanum == 0 || !self.routealt.midrangeareas[otherareanum as usize].valid {
                continue;
            }
            self.alt_routing_flood_cluster_r(otherareanum);
        }
    }

    /// `AAS_AlternativeRouteGoals`: up to `maxaltroutegoals` waypoints for
    /// routes from `startareanum` to `goalareanum` other than the shortest.
    /// `kind` is a combination of `ALTROUTEGOAL_*` limiting the candidate
    /// areas. The C `Log_Write` of each mid-range area is dropped.
    #[allow(clippy::too_many_arguments)]
    pub fn alternative_route_goals(
        &mut self,
        start: Vec3,
        startareanum: i32,
        _goal: Vec3,
        goalareanum: i32,
        travelflags: i32,
        maxaltroutegoals: usize,
        kind: i32,
    ) -> Vec<AasAltRouteGoal> {
        let mut goals = Vec::new();
        // a zero maximum would make C store one goal past the array
        if startareanum == 0 || goalareanum == 0 || maxaltroutegoals == 0 {
            return goals;
        }
        let goaltraveltime = self.area_travel_time_to_goal_area(startareanum, Some(start), goalareanum, travelflags);
        let numareas = self.areas.len();
        self.routealt.midrangeareas.clear();
        self.routealt.midrangeareas.resize(numareas, MidRangeArea::default());
        for i in 1..numareas {
            if kind & ALTROUTEGOAL_ALL == 0 {
                let contents = self.areasettings[i].contents;
                let portal_ok = kind & ALTROUTEGOAL_CLUSTERPORTALS != 0 && contents & AREACONTENTS_CLUSTERPORTAL != 0;
                let view_ok = kind & ALTROUTEGOAL_VIEWPORTALS != 0 && contents & AREACONTENTS_VIEWPORTAL != 0;
                if !portal_ok && !view_ok {
                    continue;
                }
            }
            if self.areasettings[i].numreachableareas == 0 {
                continue;
            }
            let starttime = self.area_travel_time_to_goal_area(startareanum, Some(start), i as i32, travelflags);
            if starttime == 0 || starttime as f32 > 1.1f32 * goaltraveltime as f32 {
                continue;
            }
            let goaltime = self.area_travel_time_to_goal_area(i as i32, None, goalareanum, travelflags);
            if goaltime == 0 || goaltime as f32 > 0.8f32 * goaltraveltime as f32 {
                continue;
            }
            self.routealt.midrangeareas[i] =
                MidRangeArea { valid: true, starttime: starttime as u16, goaltime: goaltime as u16 };
        }
        for i in 1..numareas {
            if !self.routealt.midrangeareas[i].valid {
                continue;
            }
            self.routealt.clusterareas.clear();
            self.alt_routing_flood_cluster_r(i as i32);
            let patch = &self.routealt.clusterareas;
            // the middle of the patch; the scale is a double expression in C
            let mut mid = Vec3::ZERO;
            for &a in patch {
                mid += self.areas[a as usize].center;
            }
            let scale = 1.0 / patch.len() as f64;
            mid = Vec3(mid.0.map(|v| (v as f64 * scale) as f32));
            let mut bestdist = 999999.0f32;
            let mut bestareanum = 0;
            for &a in patch {
                let dist = (mid - self.areas[a as usize].center).length();
                if dist < bestdist {
                    bestdist = dist;
                    bestareanum = a;
                }
            }
            let m = self.routealt.midrangeareas[bestareanum as usize];
            goals.push(AasAltRouteGoal {
                origin: self.areas[bestareanum as usize].center.into(),
                areanum: bestareanum,
                starttraveltime: m.starttime,
                goaltraveltime: m.goaltime,
                extratraveltime: (m.starttime as i32 + m.goaltime as i32 - goaltraveltime) as u16,
            });
            if goals.len() >= maxaltroutegoals {
                break;
            }
        }
        goals
    }

    /// `AAS_InitAlternativeRouting`.
    pub fn init_alternative_routing(&mut self) {
        let n = self.areas.len();
        self.routealt.midrangeareas = vec![MidRangeArea::default(); n];
        self.routealt.clusterareas = Vec::with_capacity(n);
    }

    /// `AAS_ShutdownAlternativeRouting`.
    pub fn shutdown_alternative_routing(&mut self) {
        self.routealt = RouteAltState::default();
    }
}
