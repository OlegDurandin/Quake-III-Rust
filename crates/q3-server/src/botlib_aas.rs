//! The botlib AAS and elementary action (`EA_*`) system calls (300..=423, 575..=577).
//!
//! Port of the matching part of `SV_GameSystemCalls` (`code/server/sv_game.c`).
//! The botlib exports behind them (`Init_AAS_Export` / `Init_EA_Export`,
//! `code/botlib/be_interface.c`) are the botlib functions themselves, so each
//! arm calls the [`q3_botlib`] port directly.
//!
//! Pattern: every VM argument is read first, then the botlib is called
//! through [`Ctx::with_botlib`], then results are written back to VM memory.

use q3_botlib::aas::{AasAltRouteGoal, AasPredictRoute};
use q3_common::error::Q3Result;
use q3_shared::game::imports::*;
use q3_shared::math::Vec3;
use q3_vm::{SyscallArgs, Vm, traps};

use crate::Ctx;

/// `sizeof(aas_altroutegoal_t)`: 22 bytes of fields padded to 24.
const ALT_ROUTE_GOAL_SIZE: i32 = 24;

/// Writes one `aas_altroutegoal_t` field by field (leaving the C struct's
/// tail padding untouched, as the C field assignments do).
fn write_alt_route_goal(vm: &mut Vm, addr: i32, g: &AasAltRouteGoal) -> Q3Result<()> {
    let mut b = [0u8; 22];
    for (k, bits) in g.origin.0.iter().enumerate() {
        b[4 * k..4 * k + 4].copy_from_slice(&bits.to_le_bytes());
    }
    b[12..16].copy_from_slice(&g.areanum.to_le_bytes());
    b[16..18].copy_from_slice(&g.starttraveltime.to_le_bytes());
    b[18..20].copy_from_slice(&g.goaltraveltime.to_le_bytes());
    b[20..22].copy_from_slice(&g.extratraveltime.to_le_bytes());
    vm.write_bytes(addr, &b)
}

/// Writes an `aas_predictroute_t` except `numareas`, which
/// `AAS_PredictRoute` never sets (the game's value is kept).
fn write_predict_route(vm: &mut Vm, addr: i32, r: &AasPredictRoute) -> Q3Result<()> {
    vm.write_vec3(addr, r.endpos)?;
    vm.write_i32(addr + 12, r.endarea)?;
    vm.write_i32(addr + 16, r.stopevent)?;
    vm.write_i32(addr + 20, r.endcontents)?;
    vm.write_i32(addr + 24, r.endtravelflags)?;
    vm.write_i32(addr + 32, r.time)
}

impl Ctx<'_> {
    /// Reads a `vec3_t` argument that may be NULL.
    fn opt_vec3(&mut self, addr: i32) -> Q3Result<Option<Vec3>> {
        if addr == 0 { Ok(None) } else { Ok(Some(self.vm()?.read_vec3(addr)?)) }
    }

    /// `SV_GameSystemCalls` for the botlib AAS and elementary action (`EA_*`) system calls (300..=423, 575..=577).
    pub(crate) fn botlib_aas_ea_syscall(&mut self, a: &SyscallArgs) -> Q3Result<i32> {
        let i = |n: usize| a.int(n);
        Ok(match a.int(0) {
            // be_aas_sample.c / be_aas_main.c / be_aas_entity.c
            BOTLIB_AAS_BBOX_AREAS => {
                // AAS_BBoxAreas
                let vm = self.vm()?;
                let (absmins, absmaxs) = (vm.read_vec3(i(1))?, vm.read_vec3(i(2))?);
                let (areas, maxareas) = (i(3), i(4));
                let list = self.with_botlib(|lib, _| lib.aas.bbox_areas(absmins, absmaxs, maxareas))?;
                let vm = self.vm()?;
                for (k, area) in list.iter().enumerate() {
                    vm.write_i32(areas + 4 * k as i32, *area)?;
                }
                list.len() as i32
            }
            BOTLIB_AAS_AREA_INFO => {
                // AAS_AreaInfo: 0 for a NULL info
                let (areanum, info) = (i(1), i(2));
                if info == 0 {
                    0
                } else {
                    match self.with_botlib(|lib, _| lib.aas.area_info(areanum))? {
                        Some(ai) => {
                            self.vm()?.write_pod(info, &ai)?;
                            1
                        }
                        None => 0,
                    }
                }
            }
            BOTLIB_AAS_ENTITY_INFO => {
                // AAS_EntityInfo (zeroed info on error)
                let entnum = i(1);
                let info = self.with_botlib(|lib, _| lib.aas.entity_info(entnum))?;
                self.vm()?.write_pod(i(2), &info)?;
                0
            }
            BOTLIB_AAS_INITIALIZED => self.with_botlib(|lib, _| lib.aas.initialized() as i32)?,
            BOTLIB_AAS_PRESENCE_TYPE_BOUNDING_BOX => {
                let presencetype = i(1);
                let (mins, maxs) = self.with_botlib(|lib, _| lib.aas.presence_type_bounding_box(presencetype))?;
                let vm = self.vm()?;
                vm.write_vec3(i(2), mins)?;
                vm.write_vec3(i(3), maxs)?;
                0
            }
            BOTLIB_AAS_TIME => traps::float_as_int(self.with_botlib(|lib, _| lib.aas.time())?),
            BOTLIB_AAS_POINT_AREA_NUM => {
                let point = self.vm()?.read_vec3(i(1))?;
                self.with_botlib(|lib, _| lib.aas.point_area_num(point))?
            }
            BOTLIB_AAS_POINT_REACHABILITY_AREA_INDEX => {
                // NULL origin: the number of reachability areas
                let origin = self.opt_vec3(i(1))?;
                self.with_botlib(|lib, _| lib.aas.point_reachability_area_index(origin))?
            }
            BOTLIB_AAS_TRACE_AREAS => {
                // AAS_TraceAreas: areas[0] is cleared first; points may be NULL
                let vm = self.vm()?;
                let (start, end) = (vm.read_vec3(i(1))?, vm.read_vec3(i(2))?);
                let (areas_p, points_p, maxareas) = (i(3), i(4), i(5));
                let (areas, points) = self.with_botlib(|lib, _| lib.aas.trace_areas(start, end, maxareas))?;
                let vm = self.vm()?;
                vm.write_i32(areas_p, 0)?;
                for (k, (area, point)) in areas.iter().zip(&points).enumerate() {
                    vm.write_i32(areas_p + 4 * k as i32, *area)?;
                    if points_p != 0 {
                        vm.write_vec3(points_p + 12 * k as i32, *point)?;
                    }
                }
                areas.len() as i32
            }

            // be_aas_bspq3.c
            BOTLIB_AAS_POINT_CONTENTS => {
                let point = self.vm()?.read_vec3(i(1))?;
                self.with_botlib(|lib, imp| lib.aas.point_contents(imp, point))?
            }
            BOTLIB_AAS_NEXT_BSP_ENTITY => {
                let ent = i(1);
                self.with_botlib(|lib, _| lib.aas.next_bsp_entity(ent))?
            }
            BOTLIB_AAS_VALUE_FOR_BSP_EPAIR_KEY => {
                // AAS_ValueForBSPEpairKey: empty string when not found,
                // otherwise strncpy'd into size bytes
                let (ent, key, value, size) = (i(1), self.vm()?.read_cstr(i(2))?, i(3), i(4));
                let v = self.with_botlib(|lib, _| lib.aas.value_for_bsp_epair_key(ent, &key))?;
                if size > 0 {
                    self.vm()?.write_cstr(value, v.as_deref().unwrap_or(""), size as usize)?;
                }
                v.is_some() as i32
            }
            BOTLIB_AAS_VECTOR_FOR_BSP_EPAIR_KEY => {
                let (ent, key) = (i(1), self.vm()?.read_cstr(i(2))?);
                let v = self.with_botlib(|lib, _| lib.aas.vector_for_bsp_epair_key(ent, &key))?;
                self.vm()?.write_vec3(i(3), v.unwrap_or_default())?;
                v.is_some() as i32
            }
            BOTLIB_AAS_FLOAT_FOR_BSP_EPAIR_KEY => {
                let (ent, key) = (i(1), self.vm()?.read_cstr(i(2))?);
                let v = self.with_botlib(|lib, _| lib.aas.float_for_bsp_epair_key(ent, &key))?;
                self.vm()?.write_f32(i(3), v.unwrap_or(0.0))?;
                v.is_some() as i32
            }
            BOTLIB_AAS_INT_FOR_BSP_EPAIR_KEY => {
                let (ent, key) = (i(1), self.vm()?.read_cstr(i(2))?);
                let v = self.with_botlib(|lib, _| lib.aas.int_for_bsp_epair_key(ent, &key))?;
                self.vm()?.write_i32(i(3), v.unwrap_or(0))?;
                v.is_some() as i32
            }

            // be_aas_reach.c / be_aas_route.c / be_aas_routealt.c
            BOTLIB_AAS_AREA_REACHABILITY => {
                let areanum = i(1);
                self.with_botlib(|lib, _| lib.aas.area_reachability(areanum))?
            }
            BOTLIB_AAS_AREA_TRAVEL_TIME_TO_GOAL_AREA => {
                let (areanum, origin, goalareanum, travelflags) = (i(1), self.opt_vec3(i(2))?, i(3), i(4));
                self.with_botlib(|lib, _| lib.aas.area_travel_time_to_goal_area(areanum, origin, goalareanum, travelflags))?
            }
            BOTLIB_AAS_ENABLE_ROUTING_AREA => {
                let (areanum, enable) = (i(1), i(2));
                self.with_botlib(|lib, _| lib.aas.enable_routing_area(areanum, enable))?
            }
            BOTLIB_AAS_PREDICT_ROUTE => {
                let (route_p, areanum, origin) = (i(1), i(2), self.vm()?.read_vec3(i(3))?);
                let (goalareanum, travelflags, maxareas, maxtime) = (i(4), i(5), i(6), i(7));
                let (stopevent, stopcontents, stoptfl, stopareanum) = (i(8), i(9), i(10), i(11));
                let (ok, route) = self.with_botlib(|lib, _| {
                    lib.aas.predict_route(
                        areanum,
                        origin,
                        goalareanum,
                        travelflags,
                        maxareas,
                        maxtime,
                        stopevent,
                        stopcontents,
                        stoptfl,
                        stopareanum,
                    )
                })?;
                write_predict_route(self.vm()?, route_p, &route)?;
                ok as i32
            }
            BOTLIB_AAS_ALTERNATIVE_ROUTE_GOAL => {
                // AAS_AlternativeRouteGoals
                let vm = self.vm()?;
                let (start, startareanum, goal) = (vm.read_vec3(i(1))?, i(2), vm.read_vec3(i(3))?);
                let (goalareanum, travelflags, goals_p, maxgoals, kind) = (i(4), i(5), i(6), i(7), i(8));
                let goals = self.with_botlib(|lib, _| {
                    lib.aas.alternative_route_goals(
                        start,
                        startareanum,
                        goal,
                        goalareanum,
                        travelflags,
                        maxgoals.max(0) as usize,
                        kind,
                    )
                })?;
                let vm = self.vm()?;
                for (k, g) in goals.iter().enumerate() {
                    write_alt_route_goal(vm, goals_p + ALT_ROUTE_GOAL_SIZE * k as i32, g)?;
                }
                goals.len() as i32
            }

            // be_aas_move.c
            BOTLIB_AAS_SWIMMING => {
                let origin = self.vm()?.read_vec3(i(1))?;
                self.with_botlib(|lib, imp| lib.aas.swimming(imp, origin) as i32)?
            }
            BOTLIB_AAS_PREDICT_CLIENT_MOVEMENT => {
                // AAS_PredictClientMovement: AAS_ClientMovementPrediction
                // without a target box (C passes uninitialized bounds, which
                // only SE_HITBOUNDINGBOX reads)
                let vm = self.vm()?;
                let (move_p, entnum, origin) = (i(1), i(2), vm.read_vec3(i(3))?);
                let (presencetype, onground) = (i(4), i(5) != 0);
                let (velocity, cmdmove) = (vm.read_vec3(i(6))?, vm.read_vec3(i(7))?);
                let (cmdframes, maxframes, frametime) = (i(8), i(9), a.float(10));
                let (stopevent, stopareanum, visualize) = (i(11), i(12), i(13) != 0);
                let (ok, mv) = self.with_botlib(|lib, imp| {
                    lib.aas.client_movement_prediction(
                        imp,
                        entnum,
                        origin,
                        presencetype,
                        onground,
                        velocity,
                        cmdmove,
                        cmdframes,
                        maxframes,
                        frametime,
                        stopevent,
                        stopareanum,
                        Vec3::ZERO,
                        Vec3::ZERO,
                        visualize,
                    )
                })?;
                self.vm()?.write_pod(move_p, &mv)?;
                ok as i32
            }

            // be_ea.c: client commands
            BOTLIB_EA_SAY | BOTLIB_EA_SAY_TEAM | BOTLIB_EA_COMMAND => {
                let (client, s, call) = (i(1), self.vm()?.read_cstr(i(2))?, a.int(0));
                self.with_botlib(|lib, imp| match call {
                    BOTLIB_EA_SAY => lib.ea_say(imp, client, &s),
                    BOTLIB_EA_SAY_TEAM => lib.ea_say_team(imp, client, &s),
                    _ => lib.ea_command(imp, client, &s),
                })?;
                0
            }

            // be_ea.c: input
            // retail `break`s out of the switch here (returning -1); ioq3
            // returns 0 like the other void calls (the game ignores it)
            BOTLIB_EA_ACTION => {
                let (client, action) = (i(1), i(2));
                self.with_botlib(|lib, _| lib.ea_action(client, action))?;
                0
            }
            BOTLIB_EA_SELECT_WEAPON => {
                let (client, weapon) = (i(1), i(2));
                self.with_botlib(|lib, _| lib.ea_select_weapon(client, weapon))?;
                0
            }
            call @ (BOTLIB_EA_GESTURE
            | BOTLIB_EA_TALK
            | BOTLIB_EA_ATTACK
            | BOTLIB_EA_USE
            | BOTLIB_EA_RESPAWN
            | BOTLIB_EA_CROUCH
            | BOTLIB_EA_MOVE_UP
            | BOTLIB_EA_MOVE_DOWN
            | BOTLIB_EA_MOVE_FORWARD
            | BOTLIB_EA_MOVE_BACK
            | BOTLIB_EA_MOVE_LEFT
            | BOTLIB_EA_MOVE_RIGHT
            | BOTLIB_EA_JUMP
            | BOTLIB_EA_DELAYED_JUMP
            | BOTLIB_EA_RESET_INPUT) => {
                let client = i(1);
                self.with_botlib(|lib, _| match call {
                    BOTLIB_EA_GESTURE => lib.ea_gesture(client),
                    BOTLIB_EA_TALK => lib.ea_talk(client),
                    BOTLIB_EA_ATTACK => lib.ea_attack(client),
                    BOTLIB_EA_USE => lib.ea_use(client),
                    BOTLIB_EA_RESPAWN => lib.ea_respawn(client),
                    BOTLIB_EA_CROUCH => lib.ea_crouch(client),
                    BOTLIB_EA_MOVE_UP => lib.ea_move_up(client),
                    BOTLIB_EA_MOVE_DOWN => lib.ea_move_down(client),
                    BOTLIB_EA_MOVE_FORWARD => lib.ea_move_forward(client),
                    BOTLIB_EA_MOVE_BACK => lib.ea_move_back(client),
                    BOTLIB_EA_MOVE_LEFT => lib.ea_move_left(client),
                    BOTLIB_EA_MOVE_RIGHT => lib.ea_move_right(client),
                    BOTLIB_EA_JUMP => lib.ea_jump(client),
                    BOTLIB_EA_DELAYED_JUMP => lib.ea_delayed_jump(client),
                    _ => lib.ea_reset_input(client),
                })?;
                0
            }
            BOTLIB_EA_MOVE => {
                let (client, dir, speed) = (i(1), self.vm()?.read_vec3(i(2))?, a.float(3));
                self.with_botlib(|lib, _| lib.ea_move(client, dir, speed))?;
                0
            }
            BOTLIB_EA_VIEW => {
                let (client, viewangles) = (i(1), self.vm()?.read_vec3(i(2))?);
                self.with_botlib(|lib, _| lib.ea_view(client, viewangles))?;
                0
            }
            BOTLIB_EA_END_REGULAR => {
                let (client, thinktime) = (i(1), a.float(2));
                self.with_botlib(|lib, _| lib.ea_end_regular(client, thinktime))?;
                0
            }
            BOTLIB_EA_GET_INPUT => {
                let (client, thinktime) = (i(1), a.float(2));
                let input = self.with_botlib(|lib, _| lib.ea_get_input(client, thinktime))?;
                self.vm()?.write_pod(i(3), &input)?;
                0
            }

            // numbers in 300..500 the C switch doesn't know
            n => return Err(q3_common::error::ComError::drop(format!("Bad game system trap: {n}"))),
        })
    }
}

#[cfg(test)]
mod tests {
    use q3_botlib::aas::{AasAreaInfo, AasClientMove, AasEntityInfo, AasTrace};
    use q3_botlib::ai::ea::BotInput;

    use super::*;

    /// The structs crossing the VM boundary have their C sizes (be_aas.h,
    /// botlib.h).
    #[test]
    fn vm_struct_sizes() {
        assert_eq!(size_of::<AasTrace>(), 36);
        assert_eq!(size_of::<AasEntityInfo>(), 140);
        assert_eq!(size_of::<AasAreaInfo>(), 52);
        assert_eq!(size_of::<AasClientMove>(), 84);
        assert_eq!(size_of::<AasAltRouteGoal>(), ALT_ROUTE_GOAL_SIZE as usize);
        assert_eq!(size_of::<AasPredictRoute>(), 36);
        assert_eq!(size_of::<BotInput>(), 40);
    }
}
