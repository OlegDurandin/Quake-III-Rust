//! AAS setup, map loading, per-frame updates and configstring indexes.
//!
//! Port of `code/botlib/be_aas_main.c`.

use q3_shared::math::Vec3;
use q3_shared::MAX_MODELS;

use super::bspq3::atoi;
use super::{AasWorld, MAX_CONFIGSTRINGS};
use crate::libvar::LibVars;
use crate::{bot_print, BotImport, BLERR_NOERROR, PRT_ERROR, PRT_FATAL, PRT_MESSAGE};

/// `CS_MODELS`: first model configstring.
pub const CS_MODELS: usize = 32;

/// The configstring copies of `aas_t` used to map model names to indexes.
#[derive(Debug, Clone)]
pub struct StringIndexes {
    /// `configstrings` (length `MAX_CONFIGSTRINGS`; `None` for unset).
    pub configstrings: Vec<Option<String>>,
    pub indexessetup: bool,
}

impl Default for StringIndexes {
    fn default() -> Self {
        StringIndexes { configstrings: vec![None; MAX_CONFIGSTRINGS], indexessetup: false }
    }
}

impl AasWorld {
    /// `AAS_Error`: prints a fatal botlib message.
    pub fn error(&self, text: &str) {
        bot_print!(PRT_FATAL, "{}", text);
    }

    /// `AAS_StringFromIndex`: entry `index` of the string table starting at
    /// configstring `first` with `numindexes` entries; "" if unset.
    pub fn string_from_index(&self, indexname: &str, first: usize, numindexes: usize, index: i32) -> String {
        let s = &self.strings;
        if !s.indexessetup {
            bot_print!(PRT_ERROR, "{}: index {} not setup\n", indexname, index);
            return String::new();
        }
        if index < 0 || index as usize >= numindexes {
            bot_print!(PRT_ERROR, "{}: index {} out of range\n", indexname, index);
            return String::new();
        }
        match s.configstrings.get(first + index as usize).and_then(Option::as_ref) {
            Some(v) => v.clone(),
            None => {
                if index != 0 {
                    bot_print!(PRT_ERROR, "{}: reference to unused index {}\n", indexname, index);
                }
                String::new()
            }
        }
    }

    /// `AAS_IndexFromString`: the index of `string` (case-insensitive) in
    /// the table starting at configstring `first`; 0 if absent.
    pub fn index_from_string(&self, indexname: &str, first: usize, numindexes: usize, string: &str) -> i32 {
        let s = &self.strings;
        if !s.indexessetup {
            bot_print!(PRT_ERROR, "{}: index not setup \"{}\"\n", indexname, string);
            return 0;
        }
        (0..numindexes)
            .find(|&i| {
                s.configstrings.get(first + i).and_then(Option::as_ref).is_some_and(|v| v.eq_ignore_ascii_case(string))
            })
            .map_or(0, |i| i as i32)
    }

    /// `AAS_ModelFromIndex`.
    pub fn model_from_index(&self, index: i32) -> String {
        self.string_from_index("ModelFromIndex", CS_MODELS, MAX_MODELS, index)
    }

    /// `AAS_IndexFromModel`.
    pub fn index_from_model(&self, modelname: &str) -> i32 {
        self.index_from_string("IndexFromModel", CS_MODELS, MAX_MODELS, modelname)
    }

    /// `AAS_UpdateStringIndexes`: copies the set configstrings (entries
    /// beyond `MAX_CONFIGSTRINGS` are ignored).
    pub fn update_string_indexes(&mut self, configstrings: &[Option<String>]) {
        let s = &mut self.strings;
        if s.configstrings.len() < MAX_CONFIGSTRINGS {
            s.configstrings.resize(MAX_CONFIGSTRINGS, None);
        }
        for (i, cs) in configstrings.iter().take(MAX_CONFIGSTRINGS).enumerate() {
            if let Some(cs) = cs {
                s.configstrings[i] = Some(cs.clone());
            }
        }
        s.indexessetup = true;
    }

    /// `AAS_Loaded`.
    pub fn loaded(&self) -> bool {
        self.loaded
    }

    /// `AAS_Initialized`.
    pub fn initialized(&self) -> bool {
        self.initialized
    }

    /// `AAS_SetInitialized`.
    pub fn set_initialized(&mut self) {
        self.initialized = true;
        bot_print!(PRT_MESSAGE, "AAS initialized.\n");
    }

    /// `AAS_ContinueInit`: once a file is loaded, keeps computing
    /// reachability (spread over frames); when done, clusters the areas,
    /// writes the file if asked, and sets up routing.
    ///
    /// Deviation: `aasoptimize` is ignored (`AAS_Optimize`,
    /// be_aas_optimize.c, isn't ported); a message says so.
    pub fn continue_init(&mut self, imp: &mut dyn BotImport, libvars: &mut LibVars, time: f32) {
        if !self.loaded || self.initialized {
            return;
        }
        if self.continue_init_reachability(imp, libvars, time) {
            return;
        }
        self.init_clustering(imp, libvars);
        if self.savefile || libvars.get_value("forcewrite") as i32 != 0 {
            if libvars.value("aasoptimize", "0") as i32 != 0 {
                bot_print!(PRT_MESSAGE, "AAS optimization is not supported; writing unoptimized\n");
            }
            let filename = self.filename.clone();
            if self.write_aas_file(imp, &filename) {
                bot_print!(PRT_MESSAGE, "{} written successfully\n", filename);
            } else {
                bot_print!(PRT_ERROR, "couldn't write {}\n", filename);
            }
        }
        self.init_routing(imp, libvars);
        self.set_initialized();
    }

    /// `AAS_StartFrame`: per-frame bookkeeping before the entity updates.
    pub fn start_frame(&mut self, imp: &mut dyn BotImport, libvars: &mut LibVars, time: f32) -> i32 {
        self.time = time;
        self.unlink_invalid_entities();
        self.invalidate_entities();
        self.continue_init(imp, libvars, time);
        self.route.frameroutingupdates = 0;
        if libvars.get_value("bot_developer") != 0.0 {
            if libvars.get_value("showcacheupdates") != 0.0 {
                self.routing_info();
                libvars.set("showcacheupdates", "0");
            }
            // `showmemoryusage` / `memorydump`: no botlib memory manager in Rust
            if libvars.get_value("showmemoryusage") != 0.0 {
                libvars.set("showmemoryusage", "0");
            }
            if libvars.get_value("memorydump") != 0.0 {
                libvars.set("memorydump", "0");
            }
        }
        if libvars.get_value("saveroutingcache") != 0.0 {
            self.write_route_cache(imp);
            libvars.set("saveroutingcache", "0");
        }
        self.numframes += 1;
        BLERR_NOERROR
    }

    /// `AAS_Time`.
    pub fn time(&self) -> f32 {
        self.time
    }

    /// `AAS_ProjectPointOntoVector`: projects `point` onto the line through
    /// `v_start` and `v_end`.
    pub fn project_point_onto_vector(&self, point: Vec3, v_start: Vec3, v_end: Vec3) -> Vec3 {
        let p_vec = point - v_start;
        let mut vec = v_end - v_start;
        vec.normalize();
        v_start.ma(p_vec.dot(vec), vec)
    }

    /// `AAS_LoadFiles`: the map's BSP entities and `maps/<mapname>.aas`.
    /// The file's checksum must match the `sv_mapChecksum` libvar.
    pub fn load_files(&mut self, imp: &mut dyn BotImport, libvars: &mut LibVars, mapname: &str) -> i32 {
        self.mapname = mapname.to_string();
        // the link heaps are reset after loading; drop the entities' links now
        self.reset_entity_links();
        self.load_bsp_file(imp);
        let aasfile = format!("maps/{mapname}.aas");
        let checksum = atoi(&libvars.get_string("sv_mapChecksum"));
        let errnum = self.load_aas_file(imp, &aasfile, Some(checksum));
        if errnum != BLERR_NOERROR {
            return errnum;
        }
        bot_print!(PRT_MESSAGE, "loaded {}\n", aasfile);
        self.filename = aasfile;
        BLERR_NOERROR
    }

    /// `AAS_LoadMap`: loads a new map and resets the per-map state. `None`
    /// does nothing (C: string index update only).
    pub fn load_map(&mut self, imp: &mut dyn BotImport, libvars: &mut LibVars, mapname: Option<&str>) -> i32 {
        let Some(mapname) = mapname else { return 0 };
        self.initialized = false;
        // the caches must be freed while the old area/cluster counts exist
        self.free_routing_caches();
        let errnum = self.load_files(imp, libvars, mapname);
        if errnum != BLERR_NOERROR {
            self.loaded = false;
            return errnum;
        }
        self.init_settings(libvars);
        self.init_aas_link_heap(libvars);
        self.init_aas_linked_entities();
        self.init_reachability(imp, libvars);
        self.init_alternative_routing();
        0
    }

    /// `AAS_Setup`: called when the library is loaded; sizes the entity
    /// table from the `maxclients` / `maxentities` libvars.
    pub fn setup(&mut self, libvars: &mut LibVars) -> i32 {
        self.links.maxclients = libvars.value("maxclients", "128") as i32;
        self.links.maxentities = libvars.value("maxentities", "1024") as i32;
        // the routing cache is written as soon as this is set to 1
        libvars.value("saveroutingcache", "0");
        self.links.entities = vec![Default::default(); self.links.maxentities.max(0) as usize];
        self.invalidate_entities();
        self.numframes = 0;
        BLERR_NOERROR
    }

    /// `AAS_Shutdown`: frees everything and resets the world.
    pub fn shutdown(&mut self) {
        self.shutdown_alternative_routing();
        self.dump_bsp_data();
        self.free_routing_caches();
        self.free_aas_link_heap();
        self.free_aas_linked_entities();
        self.dump_aas_data();
        *self = AasWorld::default();
        bot_print!(PRT_MESSAGE, "AAS shutdown.\n");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_indexes() {
        let mut aas = AasWorld::default();
        assert_eq!(aas.index_from_model("models/a.md3"), 0);
        let mut cs = vec![None; CS_MODELS + 3];
        cs[CS_MODELS + 1] = Some("*1".to_string());
        cs[CS_MODELS + 2] = Some("models/A.md3".to_string());
        aas.update_string_indexes(&cs);
        assert_eq!(aas.index_from_model("models/a.md3"), 2);
        assert_eq!(aas.model_from_index(1), "*1");
        assert_eq!(aas.model_from_index(5), "");
        assert_eq!(aas.model_from_index(-1), "");
    }

    #[test]
    fn project() {
        let aas = AasWorld::default();
        let p = aas.project_point_onto_vector(Vec3([3.0, 4.0, 0.0]), Vec3::default(), Vec3([10.0, 0.0, 0.0]));
        assert_eq!(p, Vec3([3.0, 0.0, 0.0]));
    }
}
