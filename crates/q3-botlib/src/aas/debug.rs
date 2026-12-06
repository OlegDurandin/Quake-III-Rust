//! Debug drawing of AAS geometry through the engine's debug lines and
//! polygons.
//!
//! Port of `code/botlib/be_aas_debug.c`. The C file-level arrays of line
//! and polygon handles (and the statics of `AAS_ShowReachableAreas`) live in
//! [`DebugState`].

use q3_shared::math::Vec3;

use super::{AasWorld, SE_ENTERLAVA, SE_ENTERSLIME, SE_ENTERWATER, SE_HITGROUND, SE_HITGROUNDAREA, SE_HITGROUNDDAMAGE, SE_TOUCHJUMPPAD};
use crate::aasfile::*;
use crate::{bot_print, BotImport, PRT_ERROR, PRT_MESSAGE};

// debug line colors (`LINECOLOR_*`, botlib.h)
pub const LINECOLOR_NONE: i32 = -1;
pub const LINECOLOR_RED: i32 = 1;
pub const LINECOLOR_GREEN: i32 = 2;
pub const LINECOLOR_BLUE: i32 = 3;
pub const LINECOLOR_YELLOW: i32 = 4;
pub const LINECOLOR_ORANGE: i32 = 5;

/// `MAX_DEBUGLINES`.
pub const MAX_DEBUGLINES: usize = 1024;
/// `MAX_DEBUGPOLYGONS`.
pub const MAX_DEBUGPOLYGONS: usize = 8192;

/// Debug drawing handles.
#[derive(Debug, Clone)]
pub struct DebugState {
    /// Engine line handles, 0 = not created.
    pub debuglines: Vec<i32>,
    pub debuglinevisible: Vec<bool>,
    pub numdebuglines: i32,
    /// Engine polygon handles, 0 = free slot.
    pub debugpolygons: Vec<i32>,
    // `AAS_ShowReachableAreas` statics
    pub show_reach: AasReachability,
    pub show_reach_index: i32,
    pub show_reach_lastareanum: i32,
    pub show_reach_lasttime: f32,
}

impl Default for DebugState {
    fn default() -> Self {
        DebugState {
            debuglines: vec![0; MAX_DEBUGLINES],
            debuglinevisible: vec![false; MAX_DEBUGLINES],
            numdebuglines: 0,
            debugpolygons: vec![0; MAX_DEBUGPOLYGONS],
            show_reach: AasReachability::default(),
            show_reach_index: 0,
            show_reach_lastareanum: 0,
            show_reach_lasttime: 0.0,
        }
    }
}

/// The name of a travel type (the strings of `AAS_PrintTravelType`).
pub fn travel_type_name(traveltype: i32) -> &'static str {
    match traveltype & TRAVELTYPE_MASK {
        TRAVEL_INVALID => "TRAVEL_INVALID",
        TRAVEL_WALK => "TRAVEL_WALK",
        TRAVEL_CROUCH => "TRAVEL_CROUCH",
        TRAVEL_BARRIERJUMP => "TRAVEL_BARRIERJUMP",
        TRAVEL_JUMP => "TRAVEL_JUMP",
        TRAVEL_LADDER => "TRAVEL_LADDER",
        TRAVEL_WALKOFFLEDGE => "TRAVEL_WALKOFFLEDGE",
        TRAVEL_SWIM => "TRAVEL_SWIM",
        TRAVEL_WATERJUMP => "TRAVEL_WATERJUMP",
        TRAVEL_TELEPORT => "TRAVEL_TELEPORT",
        TRAVEL_ELEVATOR => "TRAVEL_ELEVATOR",
        TRAVEL_ROCKETJUMP => "TRAVEL_ROCKETJUMP",
        TRAVEL_BFGJUMP => "TRAVEL_BFGJUMP",
        TRAVEL_GRAPPLEHOOK => "TRAVEL_GRAPPLEHOOK",
        TRAVEL_JUMPPAD => "TRAVEL_JUMPPAD",
        TRAVEL_FUNCBOB => "TRAVEL_FUNCBOB",
        _ => "UNKNOWN TRAVEL TYPE",
    }
}

impl DebugState {
    /// Claims up to `N` line slots that are free or hidden, marking them
    /// visible (the slot search shared by `AAS_DrawPlaneCross` and
    /// `AAS_ShowBoundingBox`).
    fn claim_lines<const N: usize>(&mut self, imp: &mut dyn BotImport) -> [Option<i32>; N] {
        let mut lines = [None; N];
        let mut j = 0;
        let mut line = 0;
        while j < N && line < MAX_DEBUGLINES {
            if self.debuglines[line] == 0 {
                self.debuglines[line] = imp.debug_line_create();
                lines[j] = Some(self.debuglines[line]);
                j += 1;
                self.debuglinevisible[line] = true;
                self.numdebuglines += 1;
            } else if !self.debuglinevisible[line] {
                lines[j] = Some(self.debuglines[line]);
                j += 1;
                self.debuglinevisible[line] = true;
            }
            line += 1;
        }
        lines
    }

    /// The first free or hidden line slot, creating its line if needed.
    fn free_line(&mut self, imp: &mut dyn BotImport) -> Option<usize> {
        for line in 0..MAX_DEBUGLINES {
            if self.debuglines[line] == 0 {
                self.debuglines[line] = imp.debug_line_create();
                self.debuglinevisible[line] = false;
                self.numdebuglines += 1;
            }
            if !self.debuglinevisible[line] {
                return Some(line);
            }
        }
        None
    }
}

fn show_line(imp: &mut dyn BotImport, line: Option<i32>, start: Vec3, end: Vec3, color: i32) {
    if let Some(l) = line {
        imp.debug_line_show(l, start, end, color);
    }
}

impl AasWorld {
    /// `AAS_ClearShownPolygons`.
    pub fn clear_shown_polygons(&mut self, imp: &mut dyn BotImport) {
        for p in &mut self.debug.debugpolygons {
            if *p != 0 {
                imp.debug_polygon_delete(*p);
            }
            *p = 0;
        }
    }

    /// `AAS_ShowPolygon`.
    pub fn show_polygon(&mut self, imp: &mut dyn BotImport, color: i32, points: &[Vec3]) {
        if let Some(p) = self.debug.debugpolygons.iter_mut().find(|p| **p == 0) {
            *p = imp.debug_polygon_create(color, points);
        }
    }

    /// `AAS_ClearShownDebugLines`.
    pub fn clear_shown_debug_lines(&mut self, imp: &mut dyn BotImport) {
        let d = &mut self.debug;
        for i in 0..MAX_DEBUGLINES {
            if d.debuglines[i] != 0 {
                imp.debug_line_delete(d.debuglines[i]);
                d.debuglines[i] = 0;
                d.debuglinevisible[i] = false;
            }
        }
    }

    /// `AAS_DebugLine`: shows a line in the first free slot.
    pub fn debug_line(&mut self, imp: &mut dyn BotImport, start: Vec3, end: Vec3, color: i32) {
        let d = &mut self.debug;
        if let Some(line) = d.free_line(imp) {
            imp.debug_line_show(d.debuglines[line], start, end, color);
            d.debuglinevisible[line] = true;
        }
    }

    /// `AAS_PermanentLine`: a line outside the slot table (never cleared).
    pub fn permanent_line(&mut self, imp: &mut dyn BotImport, start: Vec3, end: Vec3, color: i32) {
        let line = imp.debug_line_create();
        imp.debug_line_show(line, start, end, color);
    }

    /// `AAS_DrawPermanentCross`: a 3-axis cross, both as slot lines and as
    /// permanent lines (as in C).
    pub fn draw_permanent_cross(&mut self, imp: &mut dyn BotImport, origin: Vec3, size: f32, color: i32) {
        for i in 0..3 {
            let (mut start, mut end) = (origin, origin);
            start.0[i] += size;
            end.0[i] -= size;
            self.debug_line(imp, start, end, color);
            let line = imp.debug_line_create();
            imp.debug_line_show(line, start, end, color);
        }
    }

    /// `AAS_DrawPlaneCross`: a small X lying in the plane at `point`.
    pub fn draw_plane_cross(&mut self, imp: &mut dyn BotImport, point: Vec3, normal: Vec3, dist: f32, kind: i32, color: i32) {
        let (mut start1, mut end1, mut start2, mut end2) = (point, point, point, point);
        let n0 = kind.rem_euclid(3) as usize;
        let n1 = (kind + 1).rem_euclid(3) as usize;
        let n2 = (kind + 2).rem_euclid(3) as usize;
        start1.0[n1] -= 6.0;
        start1.0[n2] -= 6.0;
        end1.0[n1] += 6.0;
        end1.0[n2] += 6.0;
        start2.0[n1] += 6.0;
        start2.0[n2] -= 6.0;
        end2.0[n1] -= 6.0;
        end2.0[n2] += 6.0;
        for p in [&mut start1, &mut end1, &mut start2, &mut end2] {
            p.0[n0] = (dist - (p.0[n1] * normal.0[n1] + p.0[n2] * normal.0[n2])) / normal.0[n0];
        }
        let lines = self.debug.claim_lines::<2>(imp);
        show_line(imp, lines[0], start1, end1, color);
        show_line(imp, lines[1], start2, end2, color);
    }

    /// `AAS_ShowBoundingBox`: the 12 edges of a box, in red.
    pub fn show_bounding_box(&mut self, imp: &mut dyn BotImport, origin: Vec3, mins: Vec3, maxs: Vec3) {
        let mut c = [Vec3::default(); 8];
        c[0] = Vec3([origin.0[0] + maxs.0[0], origin.0[1] + maxs.0[1], origin.0[2] + maxs.0[2]]);
        c[1] = Vec3([origin.0[0] + mins.0[0], origin.0[1] + maxs.0[1], origin.0[2] + maxs.0[2]]);
        c[2] = Vec3([origin.0[0] + mins.0[0], origin.0[1] + mins.0[1], origin.0[2] + maxs.0[2]]);
        c[3] = Vec3([origin.0[0] + maxs.0[0], origin.0[1] + mins.0[1], origin.0[2] + maxs.0[2]]);
        for i in 0..4 {
            c[4 + i] = c[i];
            c[4 + i].0[2] = origin.0[2] + mins.0[2];
        }
        for i in 0..4 {
            let lines = self.debug.claim_lines::<3>(imp);
            show_line(imp, lines[0], c[i], c[(i + 1) & 3], LINECOLOR_RED);
            show_line(imp, lines[1], c[4 + i], c[4 + ((i + 1) & 3)], LINECOLOR_RED);
            show_line(imp, lines[2], c[i], c[4 + i], LINECOLOR_RED);
        }
    }

    /// `AAS_ShowFace`: the edges of a face in cycling colors and its normal.
    ///
    /// Out-of-range numbers are reported and then skipped (C reports and
    /// reads out of bounds anyway).
    pub fn show_face(&mut self, imp: &mut dyn BotImport, facenum: i32) {
        let Some(&face) = self.faces.get(facenum as usize) else {
            bot_print!(PRT_ERROR, "facenum {} out of range\n", facenum);
            return;
        };
        let mut color = LINECOLOR_YELLOW;
        for i in 0..face.numedges {
            let edgenum = self.edgeindex[(face.firstedge + i) as usize].unsigned_abs() as usize;
            let edge = self.edges[edgenum];
            color = match color {
                LINECOLOR_RED => LINECOLOR_GREEN,
                LINECOLOR_GREEN => LINECOLOR_BLUE,
                LINECOLOR_BLUE => LINECOLOR_YELLOW,
                _ => LINECOLOR_RED,
            };
            let (a, b) = (self.vertexes[edge.v[0] as usize], self.vertexes[edge.v[1] as usize]);
            self.debug_line(imp, a, b, color);
        }
        let normal = self.planes[face.planenum as usize].normal;
        let Some(&e) = self.edgeindex.get(face.firstedge as usize) else { return };
        let edge = self.edges[e.unsigned_abs() as usize];
        let start = self.vertexes[edge.v[0] as usize];
        let end = start.ma(20.0, normal);
        self.debug_line(imp, start, end, LINECOLOR_RED);
    }

    /// `AAS_ShowFacePolygon`: a face as a filled polygon, optionally with
    /// reversed winding.
    pub fn show_face_polygon(&mut self, imp: &mut dyn BotImport, facenum: i32, color: i32, flip: bool) {
        let Some(&face) = self.faces.get(facenum as usize) else {
            bot_print!(PRT_ERROR, "facenum {} out of range\n", facenum);
            return;
        };
        let point = |i: i32| {
            let edgenum = self.edgeindex[(face.firstedge + i) as usize];
            let edge = &self.edges[edgenum.unsigned_abs() as usize];
            self.vertexes[edge.v[(edgenum < 0) as usize] as usize]
        };
        // C collects at most 128 points
        let n = face.numedges.min(128);
        let points: Vec<Vec3> = if flip { (0..n).rev().map(point).collect() } else { (0..n).map(point).collect() };
        self.show_polygon(imp, color, &points);
    }

    /// `AAS_ShowArea`: the edges of an area (optionally only of its ground
    /// and ladder faces) in cycling colors.
    pub fn show_area(&mut self, imp: &mut dyn BotImport, areanum: i32, groundfacesonly: bool) {
        if areanum < 0 || areanum as usize >= self.areas.len() {
            bot_print!(PRT_ERROR, "area {} out of range [0, {}]\n", areanum, self.areas.len());
            return;
        }
        let area = self.areas[areanum as usize];
        let mut areaedges: Vec<usize> = Vec::new();
        for i in 0..area.numfaces {
            let facenum = self.faceindex[(area.firstface + i) as usize].unsigned_abs() as usize;
            let face = &self.faces[facenum];
            if groundfacesonly && face.faceflags & (FACE_GROUND | FACE_LADDER) == 0 {
                continue;
            }
            for j in 0..face.numedges {
                let edgenum = self.edgeindex[(face.firstedge + j) as usize].unsigned_abs() as usize;
                if !areaedges.contains(&edgenum) && areaedges.len() < MAX_DEBUGLINES {
                    areaedges.push(edgenum);
                }
            }
        }
        let mut color = 0;
        for &e in &areaedges {
            let Some(line) = self.debug.free_line(imp) else { return };
            let edge = self.edges[e];
            color = match color {
                LINECOLOR_RED => LINECOLOR_BLUE,
                LINECOLOR_BLUE => LINECOLOR_GREEN,
                LINECOLOR_GREEN => LINECOLOR_YELLOW,
                _ => LINECOLOR_RED,
            };
            let (a, b) = (self.vertexes[edge.v[0] as usize], self.vertexes[edge.v[1] as usize]);
            imp.debug_line_show(self.debug.debuglines[line], a, b, color);
            self.debug.debuglinevisible[line] = true;
        }
    }

    /// `AAS_ShowAreaPolygons`: an area's faces as polygons facing outwards.
    pub fn show_area_polygons(&mut self, imp: &mut dyn BotImport, areanum: i32, color: i32, groundfacesonly: bool) {
        if areanum < 0 || areanum as usize >= self.areas.len() {
            bot_print!(PRT_ERROR, "area {} out of range [0, {}]\n", areanum, self.areas.len());
            return;
        }
        let area = self.areas[areanum as usize];
        for i in 0..area.numfaces {
            let facenum = self.faceindex[(area.firstface + i) as usize].unsigned_abs() as usize;
            let face = self.faces[facenum];
            if groundfacesonly && face.faceflags & (FACE_GROUND | FACE_LADDER) == 0 {
                continue;
            }
            self.show_face_polygon(imp, facenum as i32, color, face.frontarea != areanum);
        }
    }

    /// `AAS_DrawCross`.
    pub fn draw_cross(&mut self, imp: &mut dyn BotImport, origin: Vec3, size: f32, color: i32) {
        for i in 0..3 {
            let (mut start, mut end) = (origin, origin);
            start.0[i] += size;
            end.0[i] -= size;
            self.debug_line(imp, start, end, color);
        }
    }

    /// `AAS_PrintTravelType`: prints the travel type name. C only prints in
    /// `DEBUG` builds; this prints in debug builds.
    pub fn print_travel_type(&self, traveltype: i32) {
        if cfg!(debug_assertions) {
            bot_print!(PRT_MESSAGE, "{}", travel_type_name(traveltype));
        }
    }

    /// `AAS_DrawArrow`.
    pub fn draw_arrow(&mut self, imp: &mut dyn BotImport, start: Vec3, end: Vec3, linecolor: i32, arrowcolor: i32) {
        let up = Vec3([0.0, 0.0, 1.0]);
        let mut dir = end - start;
        dir.normalize();
        let dot = dir.dot(up) as f64;
        let cross = if !(-0.99..=0.99).contains(&dot) { Vec3([1.0, 0.0, 0.0]) } else { dir.cross(up) };
        let p = end.ma(-6.0, dir);
        let p1 = p.ma(6.0, cross);
        let p2 = p.ma(-6.0, cross);
        self.debug_line(imp, start, end, linecolor);
        self.debug_line(imp, p1, end, arrowcolor);
        self.debug_line(imp, p2, end, arrowcolor);
    }

    /// `AAS_ShowReachability`: the destination area, an arrow, and for
    /// jumps, rocket jumps and jump pads a predicted (visualized) movement.
    pub fn show_reachability(&mut self, imp: &mut dyn BotImport, reach: AasReachability) {
        self.show_area_polygons(imp, reach.areanum, 5, true);
        self.draw_arrow(imp, reach.start, reach.end, LINECOLOR_BLUE, LINECOLOR_YELLOW);
        let tt = reach.traveltype & TRAVELTYPE_MASK;
        let mut flat_dir = reach.end - reach.start;
        flat_dir.0[2] = 0.0;
        flat_dir.normalize();
        if tt == TRAVEL_JUMP || tt == TRAVEL_WALKOFFLEDGE {
            let jumpvel = self.settings.phys_jumpvel;
            let speed = self.horizontal_velocity_for_jump(jumpvel, reach.start, reach.end).unwrap_or(self.settings.phys_maxvelocity);
            let velocity = flat_dir.scale(speed);
            let cmdmove = Vec3([0.0, 0.0, jumpvel]);
            let _ = self.predict_client_movement(
                imp,
                -1,
                reach.start,
                PRESENCE_NORMAL,
                true,
                velocity,
                cmdmove,
                3,
                30,
                0.1,
                SE_HITGROUND | SE_ENTERWATER | SE_ENTERSLIME | SE_ENTERLAVA | SE_HITGROUNDDAMAGE,
                0,
                true,
            );
            if tt == TRAVEL_JUMP {
                let runstart = self.jump_reach_run_start(imp, &reach);
                self.draw_cross(imp, runstart, 4.0, LINECOLOR_BLUE);
            }
        } else if tt == TRAVEL_ROCKETJUMP {
            let zvel = self.rocket_jump_z_velocity(imp, reach.start);
            let speed = self.horizontal_velocity_for_jump(zvel, reach.start, reach.end).unwrap_or(self.settings.phys_maxvelocity);
            let cmdmove = flat_dir.scale(speed);
            let velocity = Vec3([0.0, 0.0, zvel]);
            let _ = self.predict_client_movement(
                imp,
                -1,
                reach.start,
                PRESENCE_NORMAL,
                true,
                velocity,
                cmdmove,
                30,
                30,
                0.1,
                SE_ENTERWATER | SE_ENTERSLIME | SE_ENTERLAVA | SE_HITGROUNDDAMAGE | SE_TOUCHJUMPPAD | SE_HITGROUNDAREA,
                reach.areanum,
                true,
            );
        } else if tt == TRAVEL_JUMPPAD {
            // jump pad reachabilities store the horizontal speed in edgenum
            // and the vertical speed in facenum
            let mut velocity = flat_dir.scale(reach.edgenum as f32);
            velocity.0[2] = reach.facenum as f32;
            let _ = self.predict_client_movement(
                imp,
                -1,
                reach.start,
                PRESENCE_NORMAL,
                true,
                velocity,
                Vec3::default(),
                30,
                30,
                0.1,
                SE_ENTERWATER | SE_ENTERSLIME | SE_ENTERLAVA | SE_HITGROUNDDAMAGE | SE_TOUCHJUMPPAD | SE_HITGROUNDAREA,
                reach.areanum,
                true,
            );
        }
    }

    /// `AAS_ShowReachableAreas`: cycles through the reachabilities of an
    /// area, one every 1.5 seconds, and shows the current one.
    pub fn show_reachable_areas(&mut self, imp: &mut dyn BotImport, areanum: i32) {
        if areanum != self.debug.show_reach_lastareanum {
            self.debug.show_reach_index = 0;
            self.debug.show_reach_lastareanum = areanum;
        }
        let Some(&settings) = self.areasettings.get(areanum as usize) else { return };
        if settings.numreachableareas == 0 {
            return;
        }
        if self.debug.show_reach_index >= settings.numreachableareas {
            self.debug.show_reach_index = 0;
        }
        if (self.time() - self.debug.show_reach_lasttime) as f64 > 1.5 {
            let r = (settings.firstreachablearea + self.debug.show_reach_index) as usize;
            self.debug.show_reach = self.reachability[r];
            self.debug.show_reach_index += 1;
            self.debug.show_reach_lasttime = self.time();
            self.print_travel_type(self.debug.show_reach.traveltype & TRAVELTYPE_MASK);
            bot_print!(PRT_MESSAGE, "\n");
        }
        let reach = self.debug.show_reach;
        self.show_reachability(imp, reach);
    }

    /// `AAS_FloodAreas_r`.
    fn flood_areas_r(&mut self, imp: &mut dyn BotImport, areanum: i32, cluster: i32, done: &mut [bool]) {
        self.show_area_polygons(imp, areanum, 1, true);
        let area = self.areas[areanum as usize];
        let settings = self.areasettings[areanum as usize];
        let faces = (0..area.numfaces).map(|i| {
            let face = &self.faces[self.faceindex[(area.firstface + i) as usize].unsigned_abs() as usize];
            if face.frontarea == areanum {
                face.backarea
            } else {
                face.frontarea
            }
        });
        let reaches = (0..settings.numreachableareas)
            .map(|i| self.reachability[(settings.firstreachablearea + i) as usize].areanum);
        let next: Vec<i32> = faces.chain(reaches).collect();
        for nextareanum in next {
            if nextareanum == 0 || done[nextareanum as usize] {
                continue;
            }
            done[nextareanum as usize] = true;
            if self.areasettings[nextareanum as usize].contents & AREACONTENTS_VIEWPORTAL != 0 {
                continue;
            }
            if self.area_cluster(nextareanum) != cluster {
                continue;
            }
            self.flood_areas_r(imp, nextareanum, cluster, done);
        }
    }

    /// `AAS_FloodAreas`: shows every area of the cluster around `origin`
    /// reachable without passing a view portal.
    ///
    /// ioq3 fix: the `done` array is freed (here: dropped).
    pub fn flood_areas(&mut self, imp: &mut dyn BotImport, origin: Vec3) {
        if self.areas.is_empty() {
            return;
        }
        let mut done = vec![false; self.areas.len()];
        let areanum = self.point_area_num(origin);
        let cluster = self.area_cluster(areanum);
        self.flood_areas_r(imp, areanum, cluster, &mut done);
    }
}
