//! be_aas_bspc.c. The compiler shares the game's collision and routing implementations.
use crate::{Error, Result, Vec3};
use q3_botlib::{BotImport, BspSurface, BspTrace, aas::AasWorld, libvar::LibVars};
use q3_common::{cm::ClipMap, cvar::Cvars};
use std::path::Path;
pub(super) struct Imports {
    cm: ClipMap,
    capsule: bool,
}
impl Imports {
    /// `AAS_InitBotImport`, with the world collision model from `CM_LoadMap`.
    pub fn load(path: &Path, bytes: Vec<u8>, capsule: bool) -> Result<(Self, i32)> {
        let mut cm = ClipMap::new(&mut Cvars::new());
        let checksum = cm
            .load_map(&path.to_string_lossy(), false, |_| Some(bytes))
            .map_err(|e| Error(e.to_string()))?;
        Ok((Self { cm, capsule }, checksum))
    }
}
impl BotImport for Imports {
    /// `BotImport_Trace`.
    fn trace(
        &mut self,
        start: Vec3,
        mins: Vec3,
        maxs: Vec3,
        end: Vec3,
        _pass: i32,
        mask: i32,
    ) -> BspTrace {
        let t = self
            .cm
            .box_trace(start, end, mins, maxs, 0, mask, self.capsule)
            .expect("validated world collision model");
        BspTrace {
            allsolid: t.allsolid,
            startsolid: t.startsolid,
            fraction: t.fraction,
            endpos: t.endpos,
            plane: t.plane,
            ent: t.entity_num,
            contents: t.contents,
            surface: BspSurface {
                flags: t.surface_flags,
                ..Default::default()
            },
            ..Default::default()
        }
    }
    fn entity_trace(&mut self, _: Vec3, _: Vec3, _: Vec3, _: Vec3, _: i32, _: i32) -> BspTrace {
        unreachable!("bspc has no dynamic entities")
    }
    /// `BotImport_PointContents`.
    fn point_contents(&mut self, p: Vec3) -> i32 {
        self.cm
            .point_contents(p, 0)
            .expect("validated world collision model")
    }
    fn in_pvs(&mut self, _: Vec3, _: Vec3) -> bool {
        unreachable!("unused bspc import")
    }
    /// `BotImport_BSPEntityData`.
    fn bsp_entity_data(&mut self) -> String {
        self.cm.entity_string().to_owned()
    }
    /// `BotImport_BSPModelMinsMaxsOrigin`. C uses the updated minimum to compute the maximum.
    fn bsp_model_mins_maxs_origin(&mut self, m: i32, angles: Vec3) -> (Vec3, Vec3, Vec3) {
        let Ok((mut lo, mut hi)) = self
            .cm
            .inline_model(m)
            .and_then(|h| self.cm.model_bounds(h))
        else {
            return (Vec3::ZERO, Vec3::ZERO, Vec3::ZERO);
        };
        if angles != Vec3::ZERO {
            let r = Vec3([q3_shared::math::radius_from_bounds(lo, hi); 3]);
            lo = (lo + hi) * 0.5 - r;
            hi = (lo + hi) * 0.5 + r;
        }
        (lo, hi, Vec3::ZERO)
    }
    fn bot_client_command(&mut self, _: i32, _: &str) {
        unreachable!("unused bspc import")
    }
    fn read_file(&mut self, path: &str) -> Option<Vec<u8>> {
        std::fs::read(path).ok()
    }
    fn write_file(&mut self, path: &str, data: &[u8]) -> bool {
        std::fs::write(path, data).is_ok()
    }
}
/// `AAS_CalcReachAndClusters`.
pub(super) fn reach_and_clusters(
    world: &mut AasWorld,
    imp: &mut Imports,
    checksum: i32,
    vars: &mut LibVars,
) {
    world.bspchecksum = checksum;
    world.loaded = true;
    world.load_bsp_file(imp);
    world.init_settings(vars);
    world.init_aas_link_heap(vars);
    world.init_aas_linked_entities();
    world.reachability.clear();
    world.clusters.clear();
    world.set_view_portals_as_cluster_portals();
    world.init_reachability(imp, vars);
    let mut time = 0.;
    while world.continue_init_reachability(imp, vars, time) {
        time += 1.;
    }
    world.init_clustering(imp, vars);
}
